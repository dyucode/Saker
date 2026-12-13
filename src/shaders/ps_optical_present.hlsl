// Saker 1.1a Stage 2: Cinema Optical Present Pixel Shader (`ps_5_0`)
// Pure-Rust Same-Device D3D11 Pipeline combining:
// 1. Direct Dual-Plane `P010` / `NV12` sampling (`0` YUV->RGB intermediate RT copy);
// 2. Crisp 5-tap Hardware-Accelerated Catmull-Rom Cubic Luma Resampling in HQ mode;
// 3. Per-Frame Dynamically Measured ITU-R BT.2390 EETF Hermite Spline HDR10/HLG -> SDR Tone-Mapping;
// 4. Exact BT.2020 -> BT.709 Primary Gamut Mapping with Highlight Desaturation;
// 5. Triangular-PDF Interleaved Gradient Noise Ordered Dithering (zero 8-bit contour banding!).

Texture2DArray<float> tex_y : register(t0);
Texture2DArray<float2> tex_uv : register(t1);
StructuredBuffer<float4> hdr_state : register(t2);
SamplerState samp_linear : register(s0);

cbuffer PresentCB : register(b0) {
    float2 src_size;        // Coded surface dimensions (coded_w, coded_h)
    float2 inv_src_size;    // (1.0/coded_w, 1.0/coded_h)
    float2 uv_scale;        // Active visible crop ratio (src_w/coded_w, src_h/coded_h)
    float2 uv_max;          // Safe max UV clamped 0.5 texel inside visible crop (zero padding bleed!)
    uint   color_matrix;    // 0 = BT.709, 1 = BT.2020, 2 = BT.601
    uint   transfer_mode;   // 0 = SDR, 1 = PQ->SDR (BT.2390), 2 = HLG->SDR, 3 = PQ->HDR10, 4 = HLG->HDR10 PQ, 5 = DoVi P5 IPTPQc2->HDR10 PQ
    uint   quality_flags;   // bit0 = Catmull-Rom crisp HQ scaling, bit1 = ordered dithering, bit2 = 10-bit P010
    float  sdr_target_nits; // Reference display peak (e.g. 203.0 nits)
    float4 dyn_hdr;         // x = scene/master peak nits, y = avg nits, z = min nits, w = display peak nits
};

struct PSIn {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

// Fast 5-tap Catmull-Rom Cubic Luma Resampling using 5 hardware bilinear fetches!
// Delivers sharp Lanczos/Catmull-Rom micro-contrast at 3x the speed of naive 16-tap point sampling.
float sample_y_catmull_rom(float2 uv) {
    float2 sample_pos = uv * src_size;
    float2 tc1 = floor(sample_pos - 0.5) + 0.5;
    float2 f = sample_pos - tc1;
    float2 f2 = f * f;
    float2 f3 = f2 * f;

    float2 w0 = f2 - 0.5 * (f3 + f);
    float2 w1 = 1.5 * f3 - 2.5 * f2 + 1.0;
    float2 w3 = 0.5 * (f3 - f2);
    float2 w2 = 1.0 - w0 - w1 - w3;

    float2 w12 = w1 + w2;
    float2 tc0 = clamp((tc1 - 1.0) * inv_src_size, float2(0.0, 0.0), uv_max);
    float2 tc3 = clamp((tc1 + 2.0) * inv_src_size, float2(0.0, 0.0), uv_max);
    float2 tc12 = clamp((tc1 + w2 / max(w12, 1e-5)) * inv_src_size, float2(0.0, 0.0), uv_max);

    float s0 = tex_y.SampleLevel(samp_linear, float3(tc12.x, tc0.y, 0.0), 0.0);
    float s1 = tex_y.SampleLevel(samp_linear, float3(tc0.x, tc12.y, 0.0), 0.0);
    float s2 = tex_y.SampleLevel(samp_linear, float3(tc12.x, tc12.y, 0.0), 0.0);
    float s3 = tex_y.SampleLevel(samp_linear, float3(tc3.x, tc12.y, 0.0), 0.0);
    float s4 = tex_y.SampleLevel(samp_linear, float3(tc12.x, tc3.y, 0.0), 0.0);

    float cw0 = w12.x * w0.y;
    float cw1 = w0.x  * w12.y;
    float cw2 = w12.x * w12.y;
    float cw3 = w3.x  * w12.y;
    float cw4 = w12.x * w3.y;

    float sum = s0 * cw0 + s1 * cw1 + s2 * cw2 + s3 * cw3 + s4 * cw4;
    float wsum = cw0 + cw1 + cw2 + cw3 + cw4;
    return saturate(sum / max(wsum, 1e-5));
}

// SMPTE ST.2084 PQ EOTF / Inverse EOTF using fast native `exp2(log2(x) * k)` ALU paths
static const float PQ_M1     = 0.1593017578125;
static const float PQ_INV_M1 = 6.277394636015326;
static const float PQ_M2     = 78.84375;
static const float PQ_INV_M2 = 0.012683313515655966;
static const float PQ_C1     = 0.8359375;
static const float PQ_C2     = 18.8515625;
static const float PQ_C3     = 18.6875;

float3 pq_eotf(float3 pq) {
    float3 p = exp2(log2(max(pq, 1e-7)) * PQ_INV_M2);
    float3 num = max(p - PQ_C1, 0.0);
    float3 den = max(PQ_C2 - PQ_C3 * p, 1e-6);
    float3 ratio = num / den;
    return float3(
        (ratio.x <= 1e-7) ? 0.0 : exp2(log2(ratio.x) * PQ_INV_M1),
        (ratio.y <= 1e-7) ? 0.0 : exp2(log2(ratio.y) * PQ_INV_M1),
        (ratio.z <= 1e-7) ? 0.0 : exp2(log2(ratio.z) * PQ_INV_M1)
    ); // Normalized [0..1] where 1.0 == 10,000 nits
}

float pq_eotf_scalar(float pq) {
    float p = exp2(log2(max(pq, 1e-7)) * PQ_INV_M2);
    float num = max(p - PQ_C1, 0.0);
    float den = max(PQ_C2 - PQ_C3 * p, 1e-6);
    float ratio = num / den;
    return (ratio <= 1e-7) ? 0.0 : exp2(log2(ratio) * PQ_INV_M1);
}

float pq_oetf_scalar(float lin_norm) {
    float y = (lin_norm <= 1e-7) ? 0.0 : exp2(log2(lin_norm) * PQ_M1);
    float base = (PQ_C1 + PQ_C2 * y) / (1.0 + PQ_C3 * y);
    return exp2(log2(max(base, 1e-7)) * PQ_M2);
}

// ARIB STD-B67 HLG Inverse OETF -> Scene Linear
float3 hlg_inv_oetf(float3 e) {
    const float a = 0.17883277;
    const float b = 0.28466892;
    const float c = 0.55991073;
    float3 lo = (e * e) / 3.0;
    float3 hi = (exp((e - c) / a) + b) / 12.0;
    return float3(
        (e.x <= 0.5) ? lo.x : hi.x,
        (e.y <= 0.5) ? lo.y : hi.y,
        (e.z <= 0.5) ? lo.z : hi.z
    );
}

// ITU-R BT.2390 EETF Hermite Spline in PQ domain (matches MPC VR 0.11.1 Spline / libplacebo!)
float bt2390_eetf_scalar(float e1, float max_lum) {
    float ks = 1.5 * max_lum - 0.5;
    if (e1 < ks || ks >= 0.999) {
        return e1;
    }
    float t = saturate((e1 - ks) / max(1.0 - ks, 1e-5));
    float t2 = t * t;
    float t3 = t2 * t;
    float h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    float h10 = t3 - 2.0 * t2 + t;
    float h01 = -2.0 * t3 + 3.0 * t2;
    return h00 * ks + h10 * (1.0 - ks) + h01 * max_lum;
}

float3 linear_to_srgb(float3 c) {
    c = saturate(c);
    float3 lo = c * 12.92;
    float3 hi = 1.055 * exp2(log2(max(c, 0.0031308)) * 0.416666667) - 0.055;
    return float3(
        (c.x <= 0.0031308) ? lo.x : hi.x,
        (c.y <= 0.0031308) ? lo.y : hi.y,
        (c.z <= 0.0031308) ? lo.z : hi.z
    );
}

// Exact BT.2020 -> BT.709 linear primary conversion matrix
float3 bt2020_to_bt709(float3 rgb2020) {
    float r =  1.6604910 * rgb2020.r - 0.5876411 * rgb2020.g - 0.0728499 * rgb2020.b;
    float g = -0.1245505 * rgb2020.r + 1.1328999 * rgb2020.g - 0.0083494 * rgb2020.b;
    float b = -0.0181508 * rgb2020.r - 0.1005789 * rgb2020.g + 1.1187297 * rgb2020.b;
    // Soft gamut compression towards luminance to prevent neon-highlight channel clipping
    float luma = dot(max(float3(r, g, b), 0.0), float3(0.2126, 0.7152, 0.0722));
    float min_c = min(r, min(g, b));
    float3 out_c = float3(r, g, b);
    if (min_c < 0.0 && luma > 1e-5) {
        float t = luma / (luma - min_c);
        out_c = lerp(float3(luma, luma, luma), out_c, t);
    }
    return max(out_c, 0.0);
}

// Interleaved Gradient Noise (Jorge Jimenez) with triangular PDF for zero-grain debanding
float ign_tpdf_dither(float2 pixel_pos) {
    float n1 = frac(52.9829189 * frac(dot(pixel_pos, float2(0.06711056, 0.00583715))));
    float n2 = frac(52.9829189 * frac(dot(pixel_pos + float2(17.0, 31.0), float2(0.06711056, 0.00583715))));
    return (n1 + n2) - 1.0; // Triangular PDF in [-1.0 .. +1.0]
}

float4 main(PSIn inp) : SV_TARGET {
    uint rot = (quality_flags >> 3u) & 3u;
    float2 ruv = inp.uv;
    if (rot == 1u) {
        ruv = float2(inp.uv.y, 1.0 - inp.uv.x);
    } else if (rot == 2u) {
        ruv = float2(1.0 - inp.uv.x, 1.0 - inp.uv.y);
    } else if (rot == 3u) {
        ruv = float2(1.0 - inp.uv.y, inp.uv.x);
    }
    float2 uv = min(ruv * uv_scale, uv_max);
    float y_raw = ((quality_flags & 1u) != 0u)
        ? sample_y_catmull_rom(uv)
        : tex_y.SampleLevel(samp_linear, float3(uv, 0.0), 0.0);
    float2 uv_raw = tex_uv.SampleLevel(samp_linear, float3(uv, 0.0), 0.0);

    // Exact studio-range YCbCr unpacking for 10-bit P010 vs 8-bit NV12
    float y;
    float cb;
    float cr;
    if ((quality_flags & 4u) != 0u) {
        // P010: studio Y [64..940]/1024, CbCr [64..960]/1024, neutral=512/1024=0.5
        y  = saturate((y_raw - 0.0625) * 1.1689498);
        cb = (uv_raw.x - 0.5) * 1.1428571;
        cr = (uv_raw.y - 0.5) * 1.1428571;
    } else {
        // NV12: studio Y [16..235]/255, CbCr [16..240]/255, neutral=128/255
        y  = saturate((y_raw - (16.0 / 255.0)) * (255.0 / 219.0));
        cb = (uv_raw.x - (128.0 / 255.0)) * (255.0 / 224.0);
        cr = (uv_raw.y - (128.0 / 255.0)) * (255.0 / 224.0);
    }

    float3 rgb;
    if (color_matrix == 1u) {
        // ITU-R BT.2020 NCL
        rgb.r = y + 1.47460 * cr;
        rgb.g = y - 0.16455 * cb - 0.57135 * cr;
        rgb.b = y + 1.88140 * cb;
    } else if (color_matrix == 2u) {
        // ITU-R BT.601
        rgb.r = y + 1.40200 * cr;
        rgb.g = y - 0.34414 * cb - 0.71414 * cr;
        rgb.b = y + 1.77200 * cb;
    } else {
        // ITU-R BT.709
        rgb.r = y + 1.57480 * cr;
        rgb.g = y - 0.18733 * cb - 0.46812 * cr;
        rgb.b = y + 1.85560 * cb;
    }
    rgb = saturate(rgb);

    if (transfer_mode == 1u) {
        // Dynamic Measured HDR10/HDR10+/DoVi PQ -> SDR (BT.2390 EETF Hermite Spline + BT.2020->BT.709)
        float3 lin_norm = pq_eotf(rgb); // [0..1] where 1.0 == 10000 nits
        float hist_peak = max(hdr_state[0].y, 250.0);
        float measured_peak = (dyn_hdr.x > 100.0)
            ? clamp(min(hist_peak, dyn_hdr.x), 250.0, 10000.0)
            : hist_peak;
        float max_pq_src = pq_oetf_scalar(measured_peak / 10000.0);
        float max_pq_dst = pq_oetf_scalar(sdr_target_nits / 10000.0);
        float max_lum = saturate(max_pq_dst / max(max_pq_src, 1e-4));

        // Luminance-preserving BT.2390 EETF roll-off (preserves natural skin & fire hues!)
        float luma_norm = max(dot(lin_norm, float3(0.2627, 0.6780, 0.0593)), 1e-7);
        float luma_pq = pq_oetf_scalar(luma_norm);
        float e1 = saturate(luma_pq / max(max_pq_src, 1e-4));
        float e2 = bt2390_eetf_scalar(e1, max_lum);
        float mapped_pq = e2 * max_pq_src;
        float mapped_nits = pq_eotf_scalar(mapped_pq) * 10000.0;
        float scale = (mapped_nits / sdr_target_nits) / max(luma_norm * (10000.0 / sdr_target_nits), 1e-6);

        // Soft highlight desaturation as luminance approaches display ceiling
        float3 lin_sdr_2020 = lin_norm * (10000.0 / sdr_target_nits) * scale;
        float out_luma = dot(lin_sdr_2020, float3(0.2627, 0.6780, 0.0593));
        float desat = smoothstep(0.78, 1.15, out_luma) * 0.28;
        lin_sdr_2020 = lerp(lin_sdr_2020, float3(out_luma, out_luma, out_luma), desat);

        float3 lin_709 = bt2020_to_bt709(lin_sdr_2020);
        rgb = linear_to_srgb(lin_709);
    } else if (transfer_mode == 2u) {
        // ARIB STD-B67 HLG -> SDR
        float3 scene = hlg_inv_oetf(rgb);
        float ys = max(dot(scene, float3(0.2627, 0.6780, 0.0593)), 1e-6);
        float3 disp = scene * pow(ys, 0.2); // gamma = 1.2 OOTF
        float3 lin_709 = bt2020_to_bt709(disp * 1.12);
        rgb = linear_to_srgb(lin_709);
    } else if (transfer_mode == 3u) {
        // Native HDR10 PQ Pass-Through + Step 3 Dynamic HDR10+/DoVi Highlight Roll-Off when
        // scene/mastering peak (`dyn_hdr.x`) exceeds the monitor's peak ceiling (`dyn_hdr.w`)!
        float src_peak = dyn_hdr.x;
        float dst_peak = dyn_hdr.w;
        if (src_peak > dst_peak + 10.0 && dst_peak >= 300.0) {
            float3 lin_norm = pq_eotf(rgb);
            float max_pq_src = pq_oetf_scalar(clamp(src_peak, 300.0, 10000.0) / 10000.0);
            float max_pq_dst = pq_oetf_scalar(clamp(dst_peak, 300.0, 10000.0) / 10000.0);
            float max_lum = saturate(max_pq_dst / max(max_pq_src, 1e-4));

            float luma_norm = max(dot(lin_norm, float3(0.2627, 0.6780, 0.0593)), 1e-7);
            float luma_pq = pq_oetf_scalar(luma_norm);
            float e1 = saturate(luma_pq / max(max_pq_src, 1e-4));
            float e2 = bt2390_eetf_scalar(e1, max_lum);
            float mapped_norm = pq_eotf_scalar(e2 * max_pq_src);
            float scale = mapped_norm / max(luma_norm, 1e-7);
            float3 mapped_lin = saturate(lin_norm * scale);
            rgb = float3(
                pq_oetf_scalar(mapped_lin.r),
                pq_oetf_scalar(mapped_lin.g),
                pq_oetf_scalar(mapped_lin.b)
            );
        }
        // Otherwise rgb is already bit-exact BT.2020 PQ [0..1]
    } else if (transfer_mode == 4u) {
        // Step 1: Native ARIB STD-B67 HLG -> BT.2020 Linear (1000 nits ref) -> ST.2084 PQ HDR10!
        // Lights up Windows HDR10 monitors cleanly for CCTV 4K / NHK / iPhone HLG content!
        float3 scene = hlg_inv_oetf(rgb);
        float ys = max(dot(scene, float3(0.2627, 0.6780, 0.0593)), 1e-6);
        float3 disp_1000 = scene * pow(ys, 0.2); // BT.2100 HLG OOTF (gamma = 1.2)
        float3 lin_norm = saturate(disp_1000 * 0.1); // 1000 nits / 10000 nits
        rgb = float3(
            pq_oetf_scalar(lin_norm.r),
            pq_oetf_scalar(lin_norm.g),
            pq_oetf_scalar(lin_norm.b)
        );
    } else if (transfer_mode == 5u) {
        // Step 2: Dolby Vision Profile 5 IPTPQc2 (ICtCp) -> LMS -> BT.2020 Linear -> ST.2084 PQ!
        // Eliminates the infamous Profile 5 green/purple screen in pure HLSL!
        float i_ch = y;
        float ct_ch = cb;
        float cp_ch = cr;
        float3 lms_pq = saturate(float3(
            i_ch + 0.097569 * ct_ch + 0.205226 * cp_ch,
            i_ch - 0.113880 * ct_ch + 0.133217 * cp_ch,
            i_ch + 0.032615 * ct_ch - 0.676887 * cp_ch
        ));
        float3 lms_lin = pq_eotf(lms_pq);
        float3 lin_2020 = saturate(float3(
             3.4366067 * lms_lin.x - 2.5064521 * lms_lin.y + 0.0698454 * lms_lin.z,
            -0.7913296 * lms_lin.x + 1.9836005 * lms_lin.y - 0.1922709 * lms_lin.z,
            -0.0259499 * lms_lin.x - 0.0989137 * lms_lin.y + 1.1248636 * lms_lin.z
        ));
        rgb = float3(
            pq_oetf_scalar(lin_2020.r),
            pq_oetf_scalar(lin_2020.g),
            pq_oetf_scalar(lin_2020.b)
        );
    } else if (color_matrix == 1u) {
        // Wide-gamut BT.2020 SDR -> BT.709 SDR
        float3 lin = pow(max(rgb, 0.0), 2.2);
        rgb = linear_to_srgb(bt2020_to_bt709(lin));
    }

    // Triangular-PDF Ordered Dithering (eliminates 8-bit sky / dark gradient banding!)
    if ((quality_flags & 2u) != 0u) {
        float lsb = (transfer_mode >= 3u) ? (1.0 / 1023.0) : (1.0 / 255.0);
        rgb = saturate(rgb + ign_tpdf_dither(inp.pos.xy) * (0.5 * lsb));
    }

    return float4(rgb, 1.0);
}
