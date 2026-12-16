use crate::mpv_gl::{BasicState, MpvTelemetry, TrackInfo};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;
use libloading::Library;
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MAX_NVVIDCONV_W: i32 = 2560;
const MAX_NVVIDCONV_H: i32 = 1440;

type SharedWakeCb = Arc<Mutex<Option<Box<dyn Fn() + Send + Sync>>>>;

// OpenGL constants
const GL_VERSION: u32 = 0x1F02;
const GL_COLOR_BUFFER_BIT: u32 = 0x0000_4000;
const GL_TEXTURE_2D: u32 = 0x0DE1;
const GL_TEXTURE0: u32 = 0x84C0;
const GL_TEXTURE1: u32 = 0x84C1;
const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
const GL_TEXTURE_WRAP_S: u32 = 0x2802;
const GL_TEXTURE_WRAP_T: u32 = 0x2803;
const GL_LINEAR: i32 = 0x2601;
const GL_CLAMP_TO_EDGE: i32 = 0x812F;
const GL_RED: u32 = 0x1903;
const GL_RG: u32 = 0x8227;
const GL_R8: i32 = 0x8229;
const GL_RG8: i32 = 0x822B;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_UNPACK_ALIGNMENT: u32 = 0x0CF5;
const GL_UNPACK_ROW_LENGTH: u32 = 0x0CF2;
const GL_UNPACK_SKIP_ROWS: u32 = 0x0CF3;
const GL_UNPACK_SKIP_PIXELS: u32 = 0x0CF4;
const GL_PIXEL_UNPACK_BUFFER: u32 = 0x88EC;
const GL_SCISSOR_TEST: u32 = 0x0C11;
const GL_DEPTH_TEST: u32 = 0x0B71;
const GL_BLEND: u32 = 0x0BE2;
const GL_VERTEX_SHADER: u32 = 0x8B31;
const GL_FRAGMENT_SHADER: u32 = 0x8B30;
const GL_COMPILE_STATUS: u32 = 0x8B81;
const GL_LINK_STATUS: u32 = 0x8B82;
const GL_TRIANGLE_STRIP: u32 = 0x0005;

type GetProcAddrFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GetCurrentCtxFn = unsafe extern "C" fn() -> *mut c_void;
type GlGetStringFn = unsafe extern "C" fn(u32) -> *const c_char;
type GlViewportFn = unsafe extern "C" fn(c_int, c_int, c_int, c_int);
type GlClearColorFn = unsafe extern "C" fn(f32, f32, f32, f32);
type GlClearFn = unsafe extern "C" fn(u32);
type GlGenTexturesFn = unsafe extern "C" fn(c_int, *mut c_uint);
type GlDeleteTexturesFn = unsafe extern "C" fn(c_int, *const c_uint);
type GlBindTextureFn = unsafe extern "C" fn(u32, c_uint);
type GlBindBufferFn = unsafe extern "C" fn(u32, c_uint);
type GlDisableFn = unsafe extern "C" fn(u32);
type GlActiveTextureFn = unsafe extern "C" fn(u32);
type GlTexParameteriFn = unsafe extern "C" fn(u32, u32, c_int);
type GlPixelStoreiFn = unsafe extern "C" fn(u32, c_int);
type GlTexImage2DFn =
    unsafe extern "C" fn(u32, c_int, c_int, c_int, c_int, c_int, u32, u32, *const c_void);
type GlTexSubImage2DFn =
    unsafe extern "C" fn(u32, c_int, c_int, c_int, c_int, c_int, u32, u32, *const c_void);
type GlCreateShaderFn = unsafe extern "C" fn(u32) -> c_uint;
type GlShaderSourceFn = unsafe extern "C" fn(c_uint, c_int, *const *const c_char, *const c_int);
type GlCompileShaderFn = unsafe extern "C" fn(c_uint);
type GlGetShaderivFn = unsafe extern "C" fn(c_uint, u32, *mut c_int);
type GlDeleteShaderFn = unsafe extern "C" fn(c_uint);
type GlCreateProgramFn = unsafe extern "C" fn() -> c_uint;
type GlAttachShaderFn = unsafe extern "C" fn(c_uint, c_uint);
type GlLinkProgramFn = unsafe extern "C" fn(c_uint);
type GlGetProgramivFn = unsafe extern "C" fn(c_uint, u32, *mut c_int);
type GlUseProgramFn = unsafe extern "C" fn(c_uint);
type GlDeleteProgramFn = unsafe extern "C" fn(c_uint);
type GlGetUniformLocationFn = unsafe extern "C" fn(c_uint, *const c_char) -> c_int;
type GlUniform1iFn = unsafe extern "C" fn(c_int, c_int);
type GlGenVertexArraysFn = unsafe extern "C" fn(c_int, *mut c_uint);
type GlBindVertexArrayFn = unsafe extern "C" fn(c_uint);
type GlDeleteVertexArraysFn = unsafe extern "C" fn(c_int, *const c_uint);
type GlDrawArraysFn = unsafe extern "C" fn(u32, c_int, c_int);

struct GlFns {
    _gl: Library,
    _egl: Option<Library>,
    gl_get_string: GlGetStringFn,
    gl_viewport: GlViewportFn,
    gl_clear_color: GlClearColorFn,
    gl_clear: GlClearFn,
    gl_gen_textures: GlGenTexturesFn,
    gl_delete_textures: GlDeleteTexturesFn,
    gl_bind_texture: GlBindTextureFn,
    gl_bind_buffer: GlBindBufferFn,
    gl_disable: GlDisableFn,
    gl_active_texture: GlActiveTextureFn,
    gl_tex_parameteri: GlTexParameteriFn,
    gl_pixel_storei: GlPixelStoreiFn,
    gl_tex_image_2d: GlTexImage2DFn,
    gl_tex_sub_image_2d: GlTexSubImage2DFn,
    gl_create_shader: GlCreateShaderFn,
    gl_shader_source: GlShaderSourceFn,
    gl_compile_shader: GlCompileShaderFn,
    gl_get_shaderiv: GlGetShaderivFn,
    gl_delete_shader: GlDeleteShaderFn,
    gl_create_program: GlCreateProgramFn,
    gl_attach_shader: GlAttachShaderFn,
    gl_link_program: GlLinkProgramFn,
    gl_get_programiv: GlGetProgramivFn,
    gl_use_program: GlUseProgramFn,
    gl_delete_program: GlDeleteProgramFn,
    gl_get_uniform_location: GlGetUniformLocationFn,
    gl_uniform1i: GlUniform1iFn,
    gl_gen_vertex_arrays: GlGenVertexArraysFn,
    gl_bind_vertex_array: GlBindVertexArrayFn,
    gl_delete_vertex_arrays: GlDeleteVertexArraysFn,
    gl_draw_arrays: GlDrawArraysFn,
}

impl GlFns {
    fn load() -> Result<Self, String> {
        unsafe {
            let gl = Library::new("libGL.so.1")
                .or_else(|_| Library::new("libGLESv2.so.2"))
                .map_err(|e| format!("Failed to load libGL.so.1: {e}"))?;
            let egl = Library::new("libEGL.so.1").ok();

            let egl_cur = egl.as_ref().and_then(|l| {
                l.get::<GetCurrentCtxFn>(b"eglGetCurrentContext\0")
                    .ok()
                    .map(|s| *s)
            });
            let egl_proc = egl.as_ref().and_then(|l| {
                l.get::<GetProcAddrFn>(b"eglGetProcAddress\0")
                    .ok()
                    .map(|s| *s)
            });
            let glx_cur = gl
                .get::<GetCurrentCtxFn>(b"glXGetCurrentContext\0")
                .ok()
                .map(|s| *s);
            let glx_proc = gl
                .get::<GetProcAddrFn>(b"glXGetProcAddressARB\0")
                .or_else(|_| gl.get::<GetProcAddrFn>(b"glXGetProcAddress\0"))
                .ok()
                .map(|s| *s);

            let resolve = |name: &CStr| -> Result<*mut c_void, String> {
                if let (Some(cur), Some(gp)) = (egl_cur, egl_proc)
                    && !cur().is_null()
                {
                    let p = gp(name.as_ptr());
                    if !p.is_null() {
                        return Ok(p);
                    }
                }
                if let (Some(cur), Some(gp)) = (glx_cur, glx_proc)
                    && !cur().is_null()
                {
                    let p = gp(name.as_ptr());
                    if !p.is_null() {
                        return Ok(p);
                    }
                }
                if let Ok(sym) = gl.get::<*mut c_void>(name.to_bytes_with_nul()) {
                    return Ok(*sym);
                }
                if let Some(gp) = egl_proc {
                    let p = gp(name.as_ptr());
                    if !p.is_null() {
                        return Ok(p);
                    }
                }
                if let Some(gp) = glx_proc {
                    let p = gp(name.as_ptr());
                    if !p.is_null() {
                        return Ok(p);
                    }
                }
                Err(format!("Missing GL symbol: {}", name.to_string_lossy()))
            };

            macro_rules! load_fn {
                ($name:literal, $ty:ty) => {{
                    let ptr = resolve($name)?;
                    std::mem::transmute::<*mut c_void, $ty>(ptr)
                }};
            }

            Ok(Self {
                gl_get_string: load_fn!(c"glGetString", GlGetStringFn),
                gl_viewport: load_fn!(c"glViewport", GlViewportFn),
                gl_clear_color: load_fn!(c"glClearColor", GlClearColorFn),
                gl_clear: load_fn!(c"glClear", GlClearFn),
                gl_gen_textures: load_fn!(c"glGenTextures", GlGenTexturesFn),
                gl_delete_textures: load_fn!(c"glDeleteTextures", GlDeleteTexturesFn),
                gl_bind_texture: load_fn!(c"glBindTexture", GlBindTextureFn),
                gl_bind_buffer: load_fn!(c"glBindBuffer", GlBindBufferFn),
                gl_disable: load_fn!(c"glDisable", GlDisableFn),
                gl_active_texture: load_fn!(c"glActiveTexture", GlActiveTextureFn),
                gl_tex_parameteri: load_fn!(c"glTexParameteri", GlTexParameteriFn),
                gl_pixel_storei: load_fn!(c"glPixelStorei", GlPixelStoreiFn),
                gl_tex_image_2d: load_fn!(c"glTexImage2D", GlTexImage2DFn),
                gl_tex_sub_image_2d: load_fn!(c"glTexSubImage2D", GlTexSubImage2DFn),
                gl_create_shader: load_fn!(c"glCreateShader", GlCreateShaderFn),
                gl_shader_source: load_fn!(c"glShaderSource", GlShaderSourceFn),
                gl_compile_shader: load_fn!(c"glCompileShader", GlCompileShaderFn),
                gl_get_shaderiv: load_fn!(c"glGetShaderiv", GlGetShaderivFn),
                gl_delete_shader: load_fn!(c"glDeleteShader", GlDeleteShaderFn),
                gl_create_program: load_fn!(c"glCreateProgram", GlCreateProgramFn),
                gl_attach_shader: load_fn!(c"glAttachShader", GlAttachShaderFn),
                gl_link_program: load_fn!(c"glLinkProgram", GlLinkProgramFn),
                gl_get_programiv: load_fn!(c"glGetProgramiv", GlGetProgramivFn),
                gl_use_program: load_fn!(c"glUseProgram", GlUseProgramFn),
                gl_delete_program: load_fn!(c"glDeleteProgram", GlDeleteProgramFn),
                gl_get_uniform_location: load_fn!(
                    c"glGetUniformLocation",
                    GlGetUniformLocationFn
                ),
                gl_uniform1i: load_fn!(c"glUniform1i", GlUniform1iFn),
                gl_gen_vertex_arrays: load_fn!(c"glGenVertexArrays", GlGenVertexArraysFn),
                gl_bind_vertex_array: load_fn!(c"glBindVertexArray", GlBindVertexArrayFn),
                gl_delete_vertex_arrays: load_fn!(
                    c"glDeleteVertexArrays",
                    GlDeleteVertexArraysFn
                ),
                gl_draw_arrays: load_fn!(c"glDrawArrays", GlDrawArraysFn),
                _gl: gl,
                _egl: egl,
            })
        }
    }
}

struct GlQuadState {
    fns: GlFns,
    program: c_uint,
    vao: c_uint,
    tex_y: c_uint,
    tex_uv: c_uint,
    loc_bt2020: c_int,
    is_bt2020: bool,
    tex_w: i32,
    tex_h: i32,
    has_frame: bool,
}

impl GlQuadState {
    fn create() -> Result<Self, String> {
        let fns = GlFns::load()?;
        unsafe {
            let ver_ptr = (fns.gl_get_string)(GL_VERSION);
            let is_gles = if !ver_ptr.is_null() {
                CStr::from_ptr(ver_ptr)
                    .to_string_lossy()
                    .contains("OpenGL ES")
            } else {
                false
            };

            let (vs_src, fs_src) = if is_gles {
                (
                    "#version 300 es\n\
                     out vec2 v_uv;\n\
                     void main() {\n\
                       vec2 pos[4] = vec2[4](vec2(-1.0,-1.0), vec2(1.0,-1.0), vec2(-1.0,1.0), vec2(1.0,1.0));\n\
                       vec2 uv[4]  = vec2[4](vec2(0.0,1.0),  vec2(1.0,1.0),  vec2(0.0,0.0), vec2(1.0,0.0));\n\
                       gl_Position = vec4(pos[gl_VertexID], 0.0, 1.0);\n\
                       v_uv = uv[gl_VertexID];\n\
                     }\n",
                    "#version 300 es\n\
                     precision highp float;\n\
                     in vec2 v_uv;\n\
                     uniform sampler2D u_tex_y;\n\
                     uniform sampler2D u_tex_uv;\n\
                     uniform int u_bt2020;\n\
                     out vec4 frag_color;\n\
                     void main() {\n\
                       float y = (texture(u_tex_y, v_uv).r - 0.0627451) * 1.1643835;\n\
                       vec2 uv = texture(u_tex_uv, v_uv).rg - vec2(0.5, 0.5);\n\
                       vec3 rgb;\n\
                       if (u_bt2020 == 1) {\n\
                         rgb.r = y + 1.678674 * uv.y;\n\
                         rgb.g = y - 0.187326 * uv.x - 0.650424 * uv.y;\n\
                         rgb.b = y + 2.141772 * uv.x;\n\
                       } else {\n\
                         rgb.r = y + 1.792741 * uv.y;\n\
                         rgb.g = y - 0.213249 * uv.x - 0.532909 * uv.y;\n\
                         rgb.b = y + 2.112402 * uv.x;\n\
                       }\n\
                       frag_color = vec4(clamp(rgb, 0.0, 1.0), 1.0);\n\
                     }\n",
                )
            } else {
                (
                    "#version 330 core\n\
                     out vec2 v_uv;\n\
                     void main() {\n\
                       vec2 pos[4] = vec2[4](vec2(-1.0,-1.0), vec2(1.0,-1.0), vec2(-1.0,1.0), vec2(1.0,1.0));\n\
                       vec2 uv[4]  = vec2[4](vec2(0.0,1.0),  vec2(1.0,1.0),  vec2(0.0,0.0), vec2(1.0,0.0));\n\
                       gl_Position = vec4(pos[gl_VertexID], 0.0, 1.0);\n\
                       v_uv = uv[gl_VertexID];\n\
                     }\n",
                    "#version 330 core\n\
                     in vec2 v_uv;\n\
                     uniform sampler2D u_tex_y;\n\
                     uniform sampler2D u_tex_uv;\n\
                     uniform int u_bt2020;\n\
                     out vec4 frag_color;\n\
                     void main() {\n\
                       float y = (texture(u_tex_y, v_uv).r - 0.0627451) * 1.1643835;\n\
                       vec2 uv = texture(u_tex_uv, v_uv).rg - vec2(0.5, 0.5);\n\
                       vec3 rgb;\n\
                       if (u_bt2020 == 1) {\n\
                         rgb.r = y + 1.678674 * uv.y;\n\
                         rgb.g = y - 0.187326 * uv.x - 0.650424 * uv.y;\n\
                         rgb.b = y + 2.141772 * uv.x;\n\
                       } else {\n\
                         rgb.r = y + 1.792741 * uv.y;\n\
                         rgb.g = y - 0.213249 * uv.x - 0.532909 * uv.y;\n\
                         rgb.b = y + 2.112402 * uv.x;\n\
                       }\n\
                       frag_color = vec4(clamp(rgb, 0.0, 1.0), 1.0);\n\
                     }\n",
                )
            };

            let compile = |ty: u32, src: &str| -> Result<c_uint, String> {
                let sh = (fns.gl_create_shader)(ty);
                let c_src = CString::new(src).map_err(|_| "NUL in shader")?;
                let ptr = c_src.as_ptr();
                (fns.gl_shader_source)(sh, 1, &ptr, std::ptr::null());
                (fns.gl_compile_shader)(sh);
                let mut ok: c_int = 0;
                (fns.gl_get_shaderiv)(sh, GL_COMPILE_STATUS, &mut ok);
                if ok == 0 {
                    (fns.gl_delete_shader)(sh);
                    return Err(format!("GL shader compile failed (type={ty}, gles={is_gles})"));
                }
                Ok(sh)
            };

            let vs = compile(GL_VERTEX_SHADER, vs_src)?;
            let fs = match compile(GL_FRAGMENT_SHADER, fs_src) {
                Ok(s) => s,
                Err(e) => {
                    (fns.gl_delete_shader)(vs);
                    return Err(e);
                }
            };
            let program = (fns.gl_create_program)();
            (fns.gl_attach_shader)(program, vs);
            (fns.gl_attach_shader)(program, fs);
            (fns.gl_link_program)(program);
            (fns.gl_delete_shader)(vs);
            (fns.gl_delete_shader)(fs);

            let mut linked: c_int = 0;
            (fns.gl_get_programiv)(program, GL_LINK_STATUS, &mut linked);
            if linked == 0 {
                (fns.gl_delete_program)(program);
                return Err("GL program link failed".into());
            }

            let mut vao: c_uint = 0;
            (fns.gl_gen_vertex_arrays)(1, &mut vao);

            let mut textures: [c_uint; 2] = [0, 0];
            (fns.gl_gen_textures)(2, textures.as_mut_ptr());
            let tex_y = textures[0];
            let tex_uv = textures[1];
            for tex in [tex_y, tex_uv] {
                (fns.gl_bind_texture)(GL_TEXTURE_2D, tex);
                (fns.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                (fns.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                (fns.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                (fns.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            }
            (fns.gl_bind_texture)(GL_TEXTURE_2D, 0);

            (fns.gl_use_program)(program);
            let loc_y = (fns.gl_get_uniform_location)(program, c"u_tex_y".as_ptr());
            if loc_y >= 0 {
                (fns.gl_uniform1i)(loc_y, 0);
            }
            let loc_uv = (fns.gl_get_uniform_location)(program, c"u_tex_uv".as_ptr());
            if loc_uv >= 0 {
                (fns.gl_uniform1i)(loc_uv, 1);
            }
            let loc_bt2020 = (fns.gl_get_uniform_location)(program, c"u_bt2020".as_ptr());
            (fns.gl_use_program)(0);

            Ok(Self {
                fns,
                program,
                vao,
                tex_y,
                tex_uv,
                loc_bt2020,
                is_bt2020: false,
                tex_w: 0,
                tex_h: 0,
                has_frame: false,
            })
        }
    }

    fn upload_sample(&mut self, sample: &gst::Sample) {
        let Some(caps) = sample.caps() else {
            return;
        };
        let Some(buffer) = sample.buffer() else {
            return;
        };
        let Ok(info) = gst_video::VideoInfo::from_caps(caps) else {
            return;
        };
        let Ok(frame) = gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info) else {
            return;
        };
        if frame.n_planes() < 2 {
            return;
        }
        let w = frame.width() as i32;
        let h = frame.height() as i32;
        if w < 2 || h < 2 {
            return;
        }
        let uv_w = w / 2;
        let uv_h = h / 2;
        let stride_y = frame.plane_stride()[0];
        let stride_uv = frame.plane_stride()[1];
        if stride_y < w || stride_uv < uv_w * 2 || stride_uv % 2 != 0 {
            return;
        }
        let Ok(data_y) = frame.plane_data(0) else {
            return;
        };
        let Ok(data_uv) = frame.plane_data(1) else {
            return;
        };
        if data_y.len() < (stride_y as usize).saturating_mul(h as usize)
            || data_uv.len() < (stride_uv as usize).saturating_mul(uv_h as usize)
        {
            return;
        }

        self.is_bt2020 = caps
            .structure(0)
            .and_then(|s| s.get::<&str>("colorimetry").ok())
            .is_some_and(|c| c.contains("bt2020"));

        let resized = w != self.tex_w || h != self.tex_h;
        unsafe {
            (self.fns.gl_bind_buffer)(GL_PIXEL_UNPACK_BUFFER, 0);
            (self.fns.gl_pixel_storei)(GL_UNPACK_SKIP_ROWS, 0);
            (self.fns.gl_pixel_storei)(GL_UNPACK_SKIP_PIXELS, 0);

            // Plane 0: Y (GL_R8, full resolution)
            (self.fns.gl_bind_texture)(GL_TEXTURE_2D, self.tex_y);
            (self.fns.gl_pixel_storei)(GL_UNPACK_ALIGNMENT, 1);
            (self.fns.gl_pixel_storei)(GL_UNPACK_ROW_LENGTH, stride_y);
            if resized {
                (self.fns.gl_tex_image_2d)(
                    GL_TEXTURE_2D,
                    0,
                    GL_R8,
                    w,
                    h,
                    0,
                    GL_RED,
                    GL_UNSIGNED_BYTE,
                    data_y.as_ptr() as *const c_void,
                );
            } else {
                (self.fns.gl_tex_sub_image_2d)(
                    GL_TEXTURE_2D,
                    0,
                    0,
                    0,
                    w,
                    h,
                    GL_RED,
                    GL_UNSIGNED_BYTE,
                    data_y.as_ptr() as *const c_void,
                );
            }

            // Plane 1: Interleaved UV (GL_RG8, half resolution)
            (self.fns.gl_bind_texture)(GL_TEXTURE_2D, self.tex_uv);
            (self.fns.gl_pixel_storei)(GL_UNPACK_ALIGNMENT, 2);
            (self.fns.gl_pixel_storei)(GL_UNPACK_ROW_LENGTH, stride_uv / 2);
            if resized {
                (self.fns.gl_tex_image_2d)(
                    GL_TEXTURE_2D,
                    0,
                    GL_RG8,
                    uv_w,
                    uv_h,
                    0,
                    GL_RG,
                    GL_UNSIGNED_BYTE,
                    data_uv.as_ptr() as *const c_void,
                );
                self.tex_w = w;
                self.tex_h = h;
            } else {
                (self.fns.gl_tex_sub_image_2d)(
                    GL_TEXTURE_2D,
                    0,
                    0,
                    0,
                    uv_w,
                    uv_h,
                    GL_RG,
                    GL_UNSIGNED_BYTE,
                    data_uv.as_ptr() as *const c_void,
                );
            }

            (self.fns.gl_pixel_storei)(GL_UNPACK_ROW_LENGTH, 0);
            (self.fns.gl_pixel_storei)(GL_UNPACK_ALIGNMENT, 4);
            (self.fns.gl_bind_texture)(GL_TEXTURE_2D, 0);
        }
        self.has_frame = true;
    }

    fn draw(&self, view_w: i32, view_h: i32) {
        unsafe {
            (self.fns.gl_disable)(GL_SCISSOR_TEST);
            (self.fns.gl_disable)(GL_DEPTH_TEST);
            (self.fns.gl_disable)(GL_BLEND);
            (self.fns.gl_viewport)(0, 0, view_w, view_h);
            (self.fns.gl_clear_color)(0.0, 0.0, 0.0, 1.0);
            (self.fns.gl_clear)(GL_COLOR_BUFFER_BIT);

            if !self.has_frame || self.tex_w <= 0 || self.tex_h <= 0 || view_w <= 0 || view_h <= 0 {
                return;
            }

            // Compute exact letterbox / pillarbox viewport preserving source aspect ratio.
            let view_ar = view_w as f64 / view_h as f64;
            let vid_ar = self.tex_w as f64 / self.tex_h as f64;
            let (vp_x, vp_y, vp_w, vp_h) = if vid_ar > view_ar {
                let h = ((view_w as f64 / vid_ar).round() as i32).clamp(1, view_h);
                (0, (view_h - h) / 2, view_w, h)
            } else {
                let w = ((view_h as f64 * vid_ar).round() as i32).clamp(1, view_w);
                ((view_w - w) / 2, 0, w, view_h)
            };

            (self.fns.gl_viewport)(vp_x, vp_y, vp_w, vp_h);
            (self.fns.gl_use_program)(self.program);
            if self.loc_bt2020 >= 0 {
                (self.fns.gl_uniform1i)(self.loc_bt2020, i32::from(self.is_bt2020));
            }
            (self.fns.gl_active_texture)(GL_TEXTURE0);
            (self.fns.gl_bind_texture)(GL_TEXTURE_2D, self.tex_y);
            (self.fns.gl_active_texture)(GL_TEXTURE1);
            (self.fns.gl_bind_texture)(GL_TEXTURE_2D, self.tex_uv);
            (self.fns.gl_bind_vertex_array)(self.vao);
            (self.fns.gl_draw_arrays)(GL_TRIANGLE_STRIP, 0, 4);
            (self.fns.gl_bind_vertex_array)(0);
            (self.fns.gl_bind_texture)(GL_TEXTURE_2D, 0);
            (self.fns.gl_active_texture)(GL_TEXTURE0);
            (self.fns.gl_bind_texture)(GL_TEXTURE_2D, 0);
            (self.fns.gl_use_program)(0);
        }
    }

    fn destroy(&mut self) {
        unsafe {
            let texs = [self.tex_y, self.tex_uv];
            if self.tex_y != 0 || self.tex_uv != 0 {
                (self.fns.gl_delete_textures)(2, texs.as_ptr());
                self.tex_y = 0;
                self.tex_uv = 0;
            }
            if self.vao != 0 {
                (self.fns.gl_delete_vertex_arrays)(1, &self.vao);
                self.vao = 0;
            }
            if self.program != 0 {
                (self.fns.gl_delete_program)(self.program);
                self.program = 0;
            }
        }
        self.has_frame = false;
    }
}

#[derive(Clone, Debug)]
struct SrtCue {
    start_secs: f64,
    end_secs: f64,
    text: String,
}

#[derive(Default)]
struct LiveSubCue {
    text: String,
    expires_at_secs: f64,
}

#[derive(Default)]
struct SharedTelemetry {
    src_w: i64,
    src_h: i64,
    out_w: i64,
    out_h: i64,
    fps: f64,
    measured_fps: f64,
    video_codec: String,
    audio_codec: String,
    colormatrix: String,
    bitrate_mbps: f64,
    audio_channels: i64,
    hw_nvmm_confirmed: bool,
    frame_count_window: u32,
    fps_window_start: Option<Instant>,
}

#[derive(Clone)]
struct StreamEntry {
    stream_id: String,
    id: i64,
    label: String,
}

/// Jetson Orin Hardware-Accelerated Video Engine using GStreamer `playbin3` + `nvv4l2decoder` + `nvvidconv`.
pub struct GstNvdecEngine {
    playbin: gst::Element,
    latest_sample: Arc<Mutex<Option<gst::Sample>>>,
    live_sub: Arc<Mutex<LiveSubCue>>,
    external_srt: RefCell<Vec<SrtCue>>,
    sub_enabled: Cell<bool>,
    telemetry: Arc<Mutex<SharedTelemetry>>,
    wake_cb: SharedWakeCb,
    gl_quad: RefCell<Option<GlQuadState>>,
    paused: Cell<bool>,
    at_eos: Cell<bool>,
    volume: Cell<f64>,
    muted: Cell<bool>,
    speed: Cell<f64>,
    pending_seek: Cell<Option<f64>>,
    video_stream_id: RefCell<Option<String>>,
    audio_streams: RefCell<Vec<StreamEntry>>,
    sub_streams: RefCell<Vec<StreamEntry>>,
    selected_audio_idx: Cell<i64>,
    selected_sub_idx: Cell<i64>,
    has_loaded: Cell<bool>,
    fatal_error: Cell<bool>,
}

impl GstNvdecEngine {
    pub fn is_jetson_available() -> bool {
        if gst::init().is_err() {
            return false;
        }
        gst::ElementFactory::find("playbin3").is_some()
            && gst::ElementFactory::find("nvv4l2decoder").is_some()
            && gst::ElementFactory::find("nvvidconv").is_some()
            && gst::ElementFactory::find("appsink").is_some()
    }

    pub fn new(initial_volume: f64) -> Result<Self, String> {
        gst::init().map_err(|e| format!("gst::init failed: {e}"))?;

        let playbin = gst::ElementFactory::make("playbin3")
            .name("saker-playbin3")
            .build()
            .map_err(|e| format!("Failed to create playbin3: {e}"))?;

        // Build custom hardware-accelerated video sink bin:
        // nvv4l2decoder (NVMM) -> nvvidconv (hardware VIC convert + downscale <= 2560x1440) -> appsink (RGBA)
        let video_bin = gst::Bin::with_name("saker-nvdec-vbin");
        let nvvidconv = gst::ElementFactory::make("nvvidconv")
            .name("saker-nvvidconv")
            .build()
            .map_err(|e| format!("Failed to create nvvidconv: {e}"))?;
        let capsfilter = gst::ElementFactory::make("capsfilter")
            .name("saker-capsfilter")
            .build()
            .map_err(|e| format!("Failed to create capsfilter: {e}"))?;
        let initial_caps = gst::Caps::builder("video/x-raw")
            .field("format", "NV12")
            .build();
        capsfilter.set_property("caps", &initial_caps);

        let appsink = gst_app::AppSink::builder()
            .name("saker-videosink")
            .sync(true)
            .max_buffers(2)
            .drop(true)
            .qos(true)
            .enable_last_sample(false)
            .wait_on_eos(false)
            .build();

        video_bin
            .add_many([&nvvidconv, &capsfilter, appsink.upcast_ref()])
            .map_err(|e| format!("Failed to add elements to video_bin: {e}"))?;
        gst::Element::link_many([&nvvidconv, &capsfilter, appsink.upcast_ref()])
            .map_err(|e| format!("Failed to link nvvidconv -> capsfilter -> appsink: {e}"))?;

        let sink_pad = nvvidconv
            .static_pad("sink")
            .ok_or("nvvidconv missing sink pad")?;
        let ghost = gst::GhostPad::with_target(&sink_pad)
            .map_err(|e| format!("Failed to create video_bin ghost pad: {e}"))?;
        video_bin
            .add_pad(&ghost)
            .map_err(|e| format!("Failed to add ghost pad: {e}"))?;

        let telemetry = Arc::new(Mutex::new(SharedTelemetry::default()));

        // Dynamically adjust capsfilter to preserve exact aspect ratio while capping at 2560x1440 in hardware VIC.
        {
            let cf_weak = capsfilter.downgrade();
            let tel_probe = Arc::clone(&telemetry);
            sink_pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_pad, info| {
                if let Some(gst::PadProbeData::Event(ref ev)) = info.data
                    && let gst::EventView::Caps(caps_ev) = ev.view()
                {
                    let caps = caps_ev.caps();
                    if let Some(s) = caps.structure(0) {
                        let src_w = s.get::<i32>("width").unwrap_or(0);
                        let src_h = s.get::<i32>("height").unwrap_or(0);
                        if src_w > 0 && src_h > 0 {
                            let (out_w, out_h) = compute_scaled_dims(src_w, src_h);
                            if let Some(cf) = cf_weak.upgrade() {
                                let target_caps = gst::Caps::builder("video/x-raw")
                                    .field("format", "NV12")
                                    .field("width", out_w)
                                    .field("height", out_h)
                                    .build();
                                cf.set_property("caps", &target_caps);
                            }
                            if let Ok(mut t) = tel_probe.lock() {
                                t.src_w = i64::from(src_w);
                                t.src_h = i64::from(src_h);
                                t.out_w = i64::from(out_w);
                                t.out_h = i64::from(out_h);
                                t.hw_nvmm_confirmed = caps
                                    .features(0)
                                    .map(|f| f.contains("memory:NVMM"))
                                    .unwrap_or(false);
                                if let Ok(fr) = s.get::<gst::Fraction>("framerate")
                                    && fr.denom() > 0
                                {
                                    t.fps = fr.numer() as f64 / fr.denom() as f64;
                                }
                                if let Ok(cm) = s.get::<&str>("colorimetry") {
                                    t.colormatrix = cm.to_string();
                                }
                            }
                        }
                    }
                }
                gst::PadProbeReturn::Ok
            });
        }

        let latest_sample: Arc<Mutex<Option<gst::Sample>>> = Arc::new(Mutex::new(None));
        let wake_cb: SharedWakeCb = Arc::new(Mutex::new(None));

        {
            let slot_sample = Arc::clone(&latest_sample);
            let wake_sample = Arc::clone(&wake_cb);
            let tel_fps = Arc::clone(&telemetry);
            let slot_preroll = Arc::clone(&latest_sample);
            let wake_preroll = Arc::clone(&wake_cb);
            appsink.set_callbacks(
                gst_app::AppSinkCallbacks::builder()
                    .new_preroll(move |sink| {
                        let sample = sink.pull_preroll().map_err(|_| gst::FlowError::Eos)?;
                        if let Ok(mut guard) = slot_preroll.lock() {
                            *guard = Some(sample);
                        }
                        if let Ok(cb_guard) = wake_preroll.lock()
                            && let Some(cb) = cb_guard.as_ref()
                        {
                            cb();
                        }
                        Ok(gst::FlowSuccess::Ok)
                    })
                    .new_sample(move |sink| {
                        let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                        if let Ok(mut guard) = slot_sample.lock() {
                            *guard = Some(sample);
                        }
                        if let Ok(mut t) = tel_fps.lock() {
                            t.frame_count_window += 1;
                            let now = Instant::now();
                            match t.fps_window_start {
                                None => t.fps_window_start = Some(now),
                                Some(start) => {
                                    let dt = now.duration_since(start).as_secs_f64();
                                    if dt >= 0.5 {
                                        t.measured_fps = f64::from(t.frame_count_window) / dt;
                                        t.frame_count_window = 0;
                                        t.fps_window_start = Some(now);
                                    }
                                }
                            }
                        }
                        if let Ok(cb_guard) = wake_sample.lock()
                            && let Some(cb) = cb_guard.as_ref()
                        {
                            cb();
                        }
                        Ok(gst::FlowSuccess::Ok)
                    })
                    .build(),
            );
        }

        // Build lightweight text appsink accepting ANY caps so PGS bitmap subtitles
        // (`subpicture/x-pgs` in 4K BluRay REMUX) are safely drained without stalling playbin3!
        let live_sub = Arc::new(Mutex::new(LiveSubCue::default()));
        let text_sink = gst_app::AppSink::builder()
            .name("saker-textsink")
            .sync(true)
            .max_buffers(4)
            .drop(true)
            .enable_last_sample(false)
            .wait_on_eos(false)
            .build();
        {
            let sub_slot = Arc::clone(&live_sub);
            text_sink.set_callbacks(
                gst_app::AppSinkCallbacks::builder()
                    .new_sample(move |sink| {
                        let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                        let supported_text = sample
                            .caps()
                            .and_then(|c| c.structure(0))
                            .is_some_and(|s| {
                                s.name() == "text/x-raw"
                                    && matches!(
                                        s.get::<&str>("format"),
                                        Ok("utf8" | "pango-markup")
                                    )
                            });
                        if !supported_text {
                            return Ok(gst::FlowSuccess::Ok);
                        }
                        if let Some(buf) = sample.buffer()
                            && let Ok(map) = buf.map_readable()
                            && let Ok(raw) = std::str::from_utf8(map.as_slice())
                        {
                            let clean = strip_sub_markup(raw.trim());
                            let pts = buf
                                .pts()
                                .map(|t| t.nseconds() as f64 / 1e9)
                                .unwrap_or(0.0);
                            let dur = buf
                                .duration()
                                .map(|t| t.nseconds() as f64 / 1e9)
                                .unwrap_or(4.0)
                                .clamp(0.5, 12.0);
                            if let Ok(mut guard) = sub_slot.lock() {
                                guard.text = clean;
                                guard.expires_at_secs = pts + dur;
                            }
                        }
                        Ok(gst::FlowSuccess::Ok)
                    })
                    .build(),
            );
        }

        // Optimize NAS/GVFS read blocksize and NVDEC extra surfaces on Jetson Orin.
        playbin.connect("source-setup", false, |values| {
            let src = values.get(1).and_then(|v| v.get::<gst::Element>().ok())?;
            if src.factory().is_some_and(|f| f.name() == "filesrc") {
                let location = src.property::<Option<String>>("location");
                if location
                    .as_deref()
                    .is_some_and(|p| p.contains("/gvfs/") || p.contains("/mnt/") || p.contains("/media/"))
                {
                    src.set_property("blocksize", 1_048_576u32);
                }
            }
            None
        });
        playbin.connect("element-setup", false, |values| {
            let elem = values.get(1).and_then(|v| v.get::<gst::Element>().ok())?;
            if elem.factory().is_some_and(|f| f.name() == "nvv4l2decoder")
                && elem.find_property("num-extra-surfaces").is_some()
            {
                elem.set_property_from_str("num-extra-surfaces", "4");
            }
            None
        });

        playbin.set_property("video-sink", &video_bin);
        playbin.set_property("text-sink", &text_sink);
        playbin.set_property("buffer-size", 32 * 1024 * 1024_i32);
        playbin.set_property("buffer-duration", 5_000_000_000_i64);
        // Enable video | audio | text | soft-volume | native-video so NVMM bypasses software videoconvert!
        playbin.set_property_from_str("flags", "video+audio+text+soft-volume+native-video");
        let vol_norm = (initial_volume / 100.0).clamp(0.0, 1.5);
        playbin.set_property("volume", vol_norm);

        Ok(Self {
            playbin,
            latest_sample,
            live_sub,
            external_srt: RefCell::new(Vec::new()),
            sub_enabled: Cell::new(true),
            telemetry,
            wake_cb,
            gl_quad: RefCell::new(None),
            paused: Cell::new(true),
            at_eos: Cell::new(false),
            volume: Cell::new(initial_volume.clamp(0.0, 150.0)),
            muted: Cell::new(false),
            speed: Cell::new(1.0),
            pending_seek: Cell::new(None),
            video_stream_id: RefCell::new(None),
            audio_streams: RefCell::new(Vec::new()),
            sub_streams: RefCell::new(Vec::new()),
            selected_audio_idx: Cell::new(1),
            selected_sub_idx: Cell::new(1),
            has_loaded: Cell::new(false),
            fatal_error: Cell::new(false),
        })
    }

    pub fn take_fatal_error(&self) -> bool {
        self.fatal_error.replace(false)
    }

    pub fn init_gl_resources<F>(&self, on_frame_ready: F) -> Result<(), String>
    where
        F: Fn() + Send + Sync + 'static,
    {
        if self.gl_quad.borrow().is_none() {
            let quad = GlQuadState::create()?;
            *self.gl_quad.borrow_mut() = Some(quad);
        }
        if let Ok(mut guard) = self.wake_cb.lock() {
            *guard = Some(Box::new(on_frame_ready));
        }
        Ok(())
    }

    pub fn render_into_current_fbo(&self, width: i32, height: i32) {
        let mut quad_ref = self.gl_quad.borrow_mut();
        let Some(quad) = quad_ref.as_mut() else {
            return;
        };
        let next = self.latest_sample.lock().ok().and_then(|mut g| g.take());
        if let Some(sample) = next {
            quad.upload_sample(&sample);
        }
        quad.draw(width, height);
    }

    pub fn free_gl_resources(&self) {
        if let Ok(mut guard) = self.wake_cb.lock() {
            *guard = None;
        }
        if let Some(mut quad) = self.gl_quad.borrow_mut().take() {
            quad.destroy();
        }
    }

    pub fn load_file(&self, path: &str, start_secs: Option<f64>) {
        let _ = self.playbin.set_state(gst::State::Null);
        if let Ok(mut g) = self.latest_sample.lock() {
            *g = None;
        }
        if let Ok(mut s) = self.live_sub.lock() {
            s.text.clear();
            s.expires_at_secs = 0.0;
        }
        if let Ok(mut t) = self.telemetry.lock() {
            *t = SharedTelemetry::default();
        }
        self.external_srt.borrow_mut().clear();
        self.audio_streams.borrow_mut().clear();
        self.sub_streams.borrow_mut().clear();
        self.video_stream_id.borrow_mut().take();
        self.selected_audio_idx.set(1);
        self.selected_sub_idx.set(1);
        self.sub_enabled.set(true);
        self.speed.set(1.0);

        // Auto-discover adjacent .srt subtitle if present
        if let Some(srt_path) = find_adjacent_srt(path) {
            let cues = parse_srt_file(&srt_path);
            if !cues.is_empty() {
                *self.external_srt.borrow_mut() = cues;
            }
        }

        let uri = path_to_uri(path);
        self.playbin.set_property("uri", &uri);
        self.pending_seek.set(start_secs.filter(|p| *p > 1.0));
        self.paused.set(false);
        self.at_eos.set(false);
        self.fatal_error.set(false);
        self.has_loaded.set(true);
        if let Err(e) = self.playbin.set_state(gst::State::Playing) {
            eprintln!("[saker/gst] playbin3 set_state(Playing) failed: {e:?}");
        }
    }

    pub fn stop(&self) {
        let _ = self.playbin.set_state(gst::State::Null);
        if let Ok(mut g) = self.latest_sample.lock() {
            *g = None;
        }
        if let Ok(mut s) = self.live_sub.lock() {
            s.text.clear();
            s.expires_at_secs = 0.0;
        }
        if let Some(quad) = self.gl_quad.borrow_mut().as_mut() {
            quad.has_frame = false;
        }
        self.paused.set(true);
        self.at_eos.set(false);
        self.has_loaded.set(false);
    }

    pub fn toggle_pause(&self) {
        if !self.has_loaded.get() {
            return;
        }
        if self.at_eos.get() {
            self.at_eos.set(false);
            self.paused.set(false);
            self.seek_absolute(0.0);
            let _ = self.playbin.set_state(gst::State::Playing);
            return;
        }
        let next_paused = !self.paused.get();
        self.paused.set(next_paused);
        let target = if next_paused {
            gst::State::Paused
        } else {
            gst::State::Playing
        };
        let _ = self.playbin.set_state(target);
    }

    pub fn seek_absolute(&self, secs: f64) {
        if !self.has_loaded.get() {
            return;
        }
        let pos_ns = (secs.max(0.0) * 1e9) as u64;
        let rate = self.speed.get().clamp(0.25, 4.0);
        let _ = self.playbin.seek(
            rate,
            gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
            gst::SeekType::Set,
            gst::ClockTime::from_nseconds(pos_ns),
            gst::SeekType::None,
            gst::ClockTime::NONE,
        );
        if let Ok(mut s) = self.live_sub.lock() {
            s.text.clear();
            s.expires_at_secs = 0.0;
        }
    }

    pub fn seek_relative(&self, delta: f64) {
        let cur = self.query_position_secs();
        let dur = self.query_duration_secs();
        let target = if dur > 0.0 {
            (cur + delta).clamp(0.0, dur)
        } else {
            (cur + delta).max(0.0)
        };
        self.seek_absolute(target);
    }

    pub fn set_volume(&self, vol: f64) {
        let clamped = vol.clamp(0.0, 150.0);
        self.volume.set(clamped);
        self.playbin.set_property("volume", clamped / 100.0);
    }

    pub fn set_mute(&self, muted: bool) {
        self.muted.set(muted);
        self.playbin.set_property("mute", muted);
    }

    pub fn set_speed(&self, speed: f64) {
        let clamped = speed.clamp(0.25, 4.0);
        self.speed.set(clamped);
        if !self.has_loaded.get() {
            return;
        }
        let cur = self.query_position_secs();
        let pos_ns = (cur.max(0.0) * 1e9) as u64;
        let _ = self.playbin.seek(
            clamped,
            gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
            gst::SeekType::Set,
            gst::ClockTime::from_nseconds(pos_ns),
            gst::SeekType::None,
            gst::ClockTime::NONE,
        );
    }

    pub fn add_subtitle(&self, path: &str) {
        let cues = parse_srt_file(path);
        if !cues.is_empty() {
            *self.external_srt.borrow_mut() = cues;
            self.select_sub_track(999);
        }
    }

    pub fn select_audio_track(&self, id: i64) {
        self.selected_audio_idx.set(id);
        self.apply_stream_selection();
    }

    pub fn select_sub_track(&self, id: i64) {
        self.sub_enabled.set(id > 0);
        self.selected_sub_idx.set(id.max(0));
        if let Ok(mut s) = self.live_sub.lock() {
            *s = LiveSubCue::default();
        }
        self.apply_stream_selection();
    }

    fn apply_stream_selection(&self) {
        let mut ids: Vec<String> = Vec::new();
        if let Some(vid) = self.video_stream_id.borrow().as_ref() {
            ids.push(vid.clone());
        }
        let a_id = self.selected_audio_idx.get();
        if a_id > 0
            && let Some(entry) = self.audio_streams.borrow().iter().find(|e| e.id == a_id)
        {
            ids.push(entry.stream_id.clone());
        }
        let s_id = self.selected_sub_idx.get();
        if s_id > 0
            && s_id != 999
            && let Some(entry) = self.sub_streams.borrow().iter().find(|e| e.id == s_id)
        {
            ids.push(entry.stream_id.clone());
        }
        if !ids.is_empty() {
            let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
            let ev = gst::event::SelectStreams::new(&refs);
            let _ = self.playbin.send_event(ev);
        }
    }

    pub fn query_tracks(&self) -> (Vec<TrackInfo>, Vec<TrackInfo>) {
        let sel_a = self.selected_audio_idx.get();
        let sel_s = self.selected_sub_idx.get();
        let audio = self
            .audio_streams
            .borrow()
            .iter()
            .map(|e| TrackInfo {
                id: e.id,
                label: e.label.clone(),
                selected: e.id == sel_a,
            })
            .collect();
        let mut subs: Vec<TrackInfo> = self
            .sub_streams
            .borrow()
            .iter()
            .map(|e| TrackInfo {
                id: e.id,
                label: e.label.clone(),
                selected: self.sub_enabled.get() && e.id == sel_s,
            })
            .collect();
        if !self.external_srt.borrow().is_empty() {
            subs.push(TrackInfo {
                id: 999,
                label: "外挂 SRT 字幕".into(),
                selected: self.sub_enabled.get() && (sel_s == 999 || self.sub_streams.borrow().is_empty()),
            });
        }
        (audio, subs)
    }

    pub fn current_subtitle_text(&self, pos_secs: f64) -> String {
        if !self.sub_enabled.get() {
            return String::new();
        }
        let ext = self.external_srt.borrow();
        if !ext.is_empty() && (self.selected_sub_idx.get() == 999 || self.sub_streams.borrow().is_empty()) {
            for cue in ext.iter() {
                if pos_secs >= cue.start_secs && pos_secs <= cue.end_secs {
                    return cue.text.clone();
                }
            }
            return String::new();
        }
        if let Ok(guard) = self.live_sub.lock()
            && !guard.text.is_empty()
            && pos_secs <= guard.expires_at_secs + 0.15
        {
            return guard.text.clone();
        }
        String::new()
    }

    pub fn drain_events(&self) {
        let Some(bus) = self.playbin.bus() else {
            return;
        };
        while let Some(msg) = bus.pop() {
            match msg.view() {
                gst::MessageView::Error(err) => {
                    eprintln!(
                        "[saker/gst] error from {:?}: {} ({:?})",
                        err.src().map(|s| s.path_string()),
                        err.error(),
                        err.debug()
                    );
                    self.fatal_error.set(true);
                }
                gst::MessageView::Eos(_) => {
                    self.paused.set(true);
                    self.at_eos.set(true);
                    let _ = self.playbin.set_state(gst::State::Paused);
                }
                gst::MessageView::StateChanged(sc) => {
                    if sc.src().map(|s| s == &self.playbin).unwrap_or(false)
                        && matches!(sc.current(), gst::State::Paused | gst::State::Playing)
                        && let Some(target) = self.pending_seek.take()
                    {
                        let pos_ns = (target.max(0.0) * 1e9) as u64;
                        let _ = self.playbin.seek(
                            self.speed.get().clamp(0.25, 4.0),
                            gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
                            gst::SeekType::Set,
                            gst::ClockTime::from_nseconds(pos_ns),
                            gst::SeekType::None,
                            gst::ClockTime::NONE,
                        );
                    }
                }
                gst::MessageView::StreamsSelected(ss) => {
                    for s in ss.streams() {
                        let Some(sid) = s.stream_id() else {
                            continue;
                        };
                        let sid_str = sid.as_str();
                        if let Some(a) = self.audio_streams.borrow().iter().find(|e| e.stream_id == sid_str) {
                            self.selected_audio_idx.set(a.id);
                        }
                        if self.selected_sub_idx.get() != 999
                            && let Some(sub) = self.sub_streams.borrow().iter().find(|e| e.stream_id == sid_str)
                        {
                            self.selected_sub_idx.set(sub.id);
                        }
                    }
                }
                gst::MessageView::StreamCollection(sc) => {
                    let collection = sc.stream_collection();
                    let mut audio = Vec::new();
                    let mut subs = Vec::new();
                    let mut a_idx = 1_i64;
                    let mut s_idx = 1_i64;
                    for stream in collection.iter() {
                        let sid = stream
                            .stream_id()
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        let stype = stream.stream_type();
                        let tags = stream.tags();
                        let lang = tags
                            .as_ref()
                            .and_then(|t| t.get::<gst::tags::LanguageCode>())
                            .map(|v| v.get().to_uppercase())
                            .unwrap_or_default();
                        let title = tags
                            .as_ref()
                            .and_then(|t| t.get::<gst::tags::Title>())
                            .map(|v| v.get().to_string())
                            .unwrap_or_default();
                        if stype.contains(gst::StreamType::VIDEO)
                            && self.video_stream_id.borrow().is_none()
                        {
                            *self.video_stream_id.borrow_mut() = Some(sid);
                        } else if stype.contains(gst::StreamType::AUDIO) {
                            let codec = tags
                                .as_ref()
                                .and_then(|t| t.get::<gst::tags::AudioCodec>())
                                .map(|v| v.get().to_string())
                                .unwrap_or_default();
                            let label = format_track_label(&title, &lang, &codec, a_idx);
                            audio.push(StreamEntry {
                                stream_id: sid,
                                id: a_idx,
                                label,
                            });
                            a_idx += 1;
                        } else if stype.contains(gst::StreamType::TEXT) {
                            let label = format_track_label(&title, &lang, "SUB", s_idx);
                            subs.push(StreamEntry {
                                stream_id: sid,
                                id: s_idx,
                                label,
                            });
                            s_idx += 1;
                        }
                    }
                    *self.audio_streams.borrow_mut() = audio;
                    *self.sub_streams.borrow_mut() = subs;
                }
                gst::MessageView::Tag(tag_msg) => {
                    let tags = tag_msg.tags();
                    if let Ok(mut t) = self.telemetry.lock() {
                        if let Some(vc) = tags.get::<gst::tags::VideoCodec>() {
                            t.video_codec = vc.get().to_string();
                        }
                        if let Some(ac) = tags.get::<gst::tags::AudioCodec>() {
                            t.audio_codec = ac.get().to_string();
                        }
                        if let Some(br) = tags.get::<gst::tags::Bitrate>() {
                            t.bitrate_mbps = f64::from(br.get()) / 1_000_000.0;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn query_position_secs(&self) -> f64 {
        self.playbin
            .query_position::<gst::ClockTime>()
            .map(|t| t.nseconds() as f64 / 1e9)
            .unwrap_or(0.0)
    }

    fn query_duration_secs(&self) -> f64 {
        self.playbin
            .query_duration::<gst::ClockTime>()
            .map(|t| t.nseconds() as f64 / 1e9)
            .unwrap_or(0.0)
    }

    pub fn poll_basic(&self) -> BasicState {
        BasicState {
            position: self.query_position_secs().max(0.0),
            duration: self.query_duration_secs().max(0.0),
            paused: self.paused.get(),
            volume: self.volume.get(),
            muted: self.muted.get(),
        }
    }

    pub fn poll_full_telemetry(&self) -> MpvTelemetry {
        let mut out = MpvTelemetry::default();
        if let Ok(t) = self.telemetry.lock() {
            out.width = t.src_w;
            out.height = t.src_h;
            out.fps = if t.measured_fps > 1.0 {
                t.measured_fps
            } else {
                t.fps
            };
            out.video_codec = if t.video_codec.is_empty() {
                "NVDEC".into()
            } else {
                t.video_codec.clone()
            };
            out.hwdec_current = if t.hw_nvmm_confirmed {
                format!("nvv4l2decoder (NVDEC NV12 · {}×{})", t.out_w, t.out_h)
            } else {
                format!("GStreamer Software NV12 ({}×{})", t.out_w, t.out_h)
            };
            out.audio_codec = t.audio_codec.clone();
            out.current_ao = "GStreamer/PipeWire".into();
            out.audio_channels = t.audio_channels.max(2);
            out.bitrate_mbps = t.bitrate_mbps;
            out.colormatrix = t.colormatrix.clone();
        }
        out
    }
}

fn compute_scaled_dims(src_w: i32, src_h: i32) -> (i32, i32) {
    if src_w <= MAX_NVVIDCONV_W && src_h <= MAX_NVVIDCONV_H {
        return (src_w, src_h);
    }
    let scale = (f64::from(MAX_NVVIDCONV_W) / f64::from(src_w))
        .min(f64::from(MAX_NVVIDCONV_H) / f64::from(src_h));
    let w = (((f64::from(src_w) * scale).round() as i32) & !3).clamp(16, MAX_NVVIDCONV_W);
    let h = (((f64::from(src_h) * scale).round() as i32) & !3).clamp(16, MAX_NVVIDCONV_H);
    (w, h)
}

fn format_track_label(title: &str, lang: &str, codec: &str, idx: i64) -> String {
    let mut parts = Vec::new();
    if !title.is_empty() {
        parts.push(title.to_string());
    }
    if !lang.is_empty() {
        parts.push(lang.to_string());
    }
    if !codec.is_empty() {
        parts.push(codec.to_string());
    }
    if parts.is_empty() {
        format!("Track #{idx}")
    } else {
        parts.join(" · ")
    }
}

fn path_to_uri(path: &str) -> String {
    if path.contains("://") {
        return path.to_string();
    }
    let p = Path::new(path);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    };
    let s = abs.to_string_lossy();
    let mut encoded = String::from("file://");
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(*b as char);
            }
            other => {
                encoded.push_str(&format!("%{other:02X}"));
            }
        }
    }
    encoded
}

fn strip_sub_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_angle = false;
    let mut in_brace = false;
    for ch in input.chars() {
        match ch {
            '<' => in_angle = true,
            '>' if in_angle => in_angle = false,
            '{' => in_brace = true,
            '}' if in_brace => in_brace = false,
            _ if !in_angle && !in_brace => out.push(ch),
            _ => {}
        }
    }
    out.replace("\\N", "\n").replace("\\n", "\n").trim().to_string()
}

fn find_adjacent_srt(video_path: &str) -> Option<String> {
    let p = Path::new(video_path);
    let stem = p.file_stem()?.to_string_lossy();
    let parent = p.parent()?;
    for suffix in [".srt", ".zh.srt", ".chs.srt", ".en.srt"] {
        let candidate = parent.join(format!("{stem}{suffix}"));
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

fn parse_srt_timestamp(s: &str) -> Option<f64> {
    let clean = s.trim().replace(',', ".");
    let mut parts = clean.split(':');
    let h: f64 = parts.next()?.trim().parse().ok()?;
    let m: f64 = parts.next()?.trim().parse().ok()?;
    let sec: f64 = parts.next()?.trim().parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + sec)
}

fn parse_srt_file(path: &str) -> Vec<SrtCue> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let text = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut cues = Vec::new();
    for block in text.split("\n\n") {
        let mut lines = block.lines().map(str::trim).filter(|l| !l.is_empty());
        let Some(first) = lines.next() else {
            continue;
        };
        let timing_line = if first.contains("-->") {
            first
        } else {
            let Some(second) = lines.next() else {
                continue;
            };
            if !second.contains("-->") {
                continue;
            }
            second
        };
        let mut tparts = timing_line.split("-->");
        let Some(start) = tparts.next().and_then(parse_srt_timestamp) else {
            continue;
        };
        let Some(end) = tparts.next().and_then(parse_srt_timestamp) else {
            continue;
        };
        let body: Vec<&str> = lines.collect();
        if body.is_empty() {
            continue;
        }
        let cleaned = strip_sub_markup(&body.join("\n"));
        if !cleaned.is_empty() {
            cues.push(SrtCue {
                start_secs: start,
                end_secs: end,
                text: cleaned,
            });
        }
    }
    cues
}
