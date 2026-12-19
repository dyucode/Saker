import AppKit
import AVFoundation
import QuartzCore
import Metal
import OpenGL.GL3
import CMPV

private func mpvLayerUpdateCallback(_ ctx: UnsafeMutableRawPointer?) {
    guard let ctx else { return }
    let layer = Unmanaged<MPVVideoLayer>.fromOpaque(ctx).takeUnretainedValue()
    layer.scheduleRedraw()
}

public enum VideoColorOutputMode: Equatable {
    case sdrDisplayP3
    case hdrPQ
    case hdrHLG
}

/// Native macOS CoreAnimation OpenGL Layer driven by `libmpv` `mpv_render_context` (`vo=libmpv`).
/// 100% embedded inside Saker's own AppKit window (never spawns a rogue standalone mpv window),
/// with optional 16-bit half-float EDR surface (`kCGLPFAColorFloat`, `kCGLPFAColorSize = 64`),
/// content-matched Display P3 / ITU-R BT.2100 PQ / HLG color space, Retina `contentsScale`,
/// and lock-guarded GL teardown.
public final class MPVVideoLayer: CAOpenGLLayer {
    private var mpvHandle: OpaquePointer?
    private var renderContext: OpaquePointer?
    private var activeCGLContext: CGLContextObj?
    private let renderLock = NSRecursiveLock()
    private var isTornDown = false
    public private(set) var edrRequested: Bool = SakerPreferences.shared.metalGpuNextEnabled
    public private(set) var isFloatSurfaceActive: Bool = false
    public private(set) var colorOutputMode: VideoColorOutputMode = .sdrDisplayP3
    public private(set) var drawnFrameCount: Int = 0
    public var onSurfaceCapabilitiesChanged: ((Bool) -> Void)?

    public override init() {
        super.init()
        configureDefaults()
    }

    public override init(layer: Any) {
        super.init(layer: layer)
        configureDefaults()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        configureDefaults()
    }

    private func configureDefaults() {
        isAsynchronous = false
        needsDisplayOnBoundsChange = true
        autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        backgroundColor = NSColor.black.cgColor
        applyColorOutputMode(.sdrDisplayP3)
    }

    public func setEDREnabled(_ enabled: Bool) {
        edrRequested = enabled
        if !enabled {
            applyColorOutputMode(.sdrDisplayP3)
        }
        setNeedsDisplay()
    }

    public func setColorOutputMode(_ mode: VideoColorOutputMode) {
        let effective: VideoColorOutputMode = (edrRequested && isFloatSurfaceActive) ? mode : .sdrDisplayP3
        guard effective != colorOutputMode else { return }
        applyColorOutputMode(effective)
        setNeedsDisplay()
    }

    private func applyColorOutputMode(_ mode: VideoColorOutputMode) {
        colorOutputMode = mode
        if #available(macOS 10.15, *) {
            switch mode {
            case .hdrPQ:
                wantsExtendedDynamicRangeContent = true
                if let pq = CGColorSpace(name: CGColorSpace.itur_2100_PQ) {
                    colorspace = pq
                }
            case .hdrHLG:
                wantsExtendedDynamicRangeContent = true
                if let hlg = CGColorSpace(name: CGColorSpace.itur_2100_HLG) {
                    colorspace = hlg
                }
            case .sdrDisplayP3:
                wantsExtendedDynamicRangeContent = false
                if let p3 = CGColorSpace(name: CGColorSpace.displayP3) {
                    colorspace = p3
                }
            }
        }
    }

    public func attach(mpvHandle: OpaquePointer) {
        renderLock.lock()
        self.mpvHandle = mpvHandle
        self.isTornDown = false
        renderLock.unlock()
        setNeedsDisplay()
    }

    public func detach() {
        // Hold `renderLock` across the entire teardown so no concurrent `draw(inCGLContext:)`
        // can still be executing `mpv_render_context_render_gl` while we free `renderContext`.
        renderLock.lock()
        defer { renderLock.unlock() }
        isTornDown = true
        let ctx = renderContext
        let glCtx = activeCGLContext
        renderContext = nil
        activeCGLContext = nil
        mpvHandle = nil

        guard let ctx else { return }
        saker_mpv_render_context_set_update_callback(ctx, nil, nil)
        // CRITICAL: `mpv_render_context_free` MUST execute with a valid OpenGL context current!
        if let glCtx {
            CGLLockContext(glCtx)
            CGLSetCurrentContext(glCtx)
            saker_mpv_render_context_free(ctx)
            CGLSetCurrentContext(nil)
            CGLUnlockContext(glCtx)
        } else {
            let pf = copyCGLPixelFormat(forDisplayMask: 0)
            var tempCtx: CGLContextObj?
            if CGLCreateContext(pf, nil, &tempCtx) == kCGLNoError, let tempCtx {
                CGLLockContext(tempCtx)
                CGLSetCurrentContext(tempCtx)
                saker_mpv_render_context_free(ctx)
                CGLSetCurrentContext(nil)
                CGLUnlockContext(tempCtx)
                CGLDestroyContext(tempCtx)
            }
            CGLDestroyPixelFormat(pf)
        }
    }

    fileprivate func scheduleRedraw() {
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.renderLock.lock()
            let dead = self.isTornDown
            self.renderLock.unlock()
            if !dead {
                self.setNeedsDisplay()
            }
        }
    }

    public override func copyCGLPixelFormat(forDisplayMask mask: UInt32) -> CGLPixelFormatObj {
        var pix: CGLPixelFormatObj?
        var npix: GLint = 0
        var gotFloat = false

        if edrRequested {
            // Request 64-bit (16-bit half-float RGBA16F) surface for true macOS XDR Extended Dynamic Range
            let floatAttrs: [CGLPixelFormatAttribute] = [
                kCGLPFAOpenGLProfile, CGLPixelFormatAttribute(kCGLOGLPVersion_3_2_Core.rawValue),
                kCGLPFAAccelerated,
                kCGLPFADoubleBuffer,
                kCGLPFAColorFloat,
                kCGLPFAColorSize, CGLPixelFormatAttribute(64),
                kCGLPFAAllowOfflineRenderers,
                kCGLPFASupportsAutomaticGraphicsSwitching,
                CGLPixelFormatAttribute(0)
            ]
            if CGLChoosePixelFormat(floatAttrs, &pix, &npix) == kCGLNoError, pix != nil {
                gotFloat = true
            }
        }

        if pix == nil {
            let stdAttrs: [CGLPixelFormatAttribute] = [
                kCGLPFAOpenGLProfile, CGLPixelFormatAttribute(kCGLOGLPVersion_3_2_Core.rawValue),
                kCGLPFAAccelerated,
                kCGLPFADoubleBuffer,
                kCGLPFAAllowOfflineRenderers,
                kCGLPFASupportsAutomaticGraphicsSwitching,
                CGLPixelFormatAttribute(0)
            ]
            if CGLChoosePixelFormat(stdAttrs, &pix, &npix) != kCGLNoError || pix == nil {
                let fallback: [CGLPixelFormatAttribute] = [
                    kCGLPFAOpenGLProfile, CGLPixelFormatAttribute(kCGLOGLPVersion_3_2_Core.rawValue),
                    kCGLPFADoubleBuffer,
                    CGLPixelFormatAttribute(0)
                ]
                _ = CGLChoosePixelFormat(fallback, &pix, &npix)
            }
        }

        isFloatSurfaceActive = gotFloat
        if !gotFloat {
            // Never pair an 8-bit integer surface with HDR PQ/HLG EDR output!
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.applyColorOutputMode(.sdrDisplayP3)
                self.onSurfaceCapabilitiesChanged?(false)
            }
        } else {
            DispatchQueue.main.async { [weak self] in
                self?.onSurfaceCapabilitiesChanged?(true)
            }
        }
        return pix ?? super.copyCGLPixelFormat(forDisplayMask: mask)
    }

    public override func copyCGLContext(forPixelFormat pf: CGLPixelFormatObj) -> CGLContextObj {
        let ctx = super.copyCGLContext(forPixelFormat: pf)
        var swapInterval: GLint = 1
        CGLSetParameter(ctx, kCGLCPSwapInterval, &swapInterval)
        renderLock.lock()
        activeCGLContext = ctx
        renderLock.unlock()
        return ctx
    }

    public override func canDraw(
        inCGLContext ctx: CGLContextObj,
        pixelFormat pf: CGLPixelFormatObj,
        forLayerTime t: CFTimeInterval,
        displayTime ts: UnsafePointer<CVTimeStamp>?
    ) -> Bool {
        renderLock.lock()
        let active = !isTornDown && mpvHandle != nil
        renderLock.unlock()
        return active
    }

    public override func draw(
        inCGLContext ctx: CGLContextObj,
        pixelFormat pf: CGLPixelFormatObj,
        forLayerTime t: CFTimeInterval,
        displayTime ts: UnsafePointer<CVTimeStamp>?
    ) {
        renderLock.lock()
        defer { renderLock.unlock() }

        CGLLockContext(ctx)
        defer { CGLUnlockContext(ctx) }
        CGLSetCurrentContext(ctx)

        if isTornDown {
            return
        }
        activeCGLContext = ctx
        if renderContext == nil, let h = mpvHandle {
            var newCtx: OpaquePointer?
            if saker_mpv_render_context_create_gl(&newCtx, h) >= 0, let created = newCtx {
                renderContext = created
                let rawSelf = Unmanaged.passUnretained(self).toOpaque()
                saker_mpv_render_context_set_update_callback(created, mpvLayerUpdateCallback, rawSelf)
            }
        }

        guard let rctx = renderContext else {
            glClearColor(0.0, 0.0, 0.0, 1.0)
            glClear(GLbitfield(GL_COLOR_BUFFER_BIT))
            glFlush()
            CGLFlushDrawable(ctx)
            return
        }

        _ = saker_mpv_render_context_update(rctx)

        var fbo: GLint = 0
        glGetIntegerv(GLenum(GL_DRAW_FRAMEBUFFER_BINDING), &fbo)

        let scale = contentsScale > 0 ? contentsScale : 2.0
        let pixelW = max(1, Int32((bounds.width * scale).rounded()))
        let pixelH = max(1, Int32((bounds.height * scale).rounded()))

        _ = saker_mpv_render_context_render_gl(rctx, fbo, pixelW, pixelH, true)
        drawnFrameCount &+= 1
        glFlush()
        // CRITICAL: On double-buffered `CAOpenGLLayer` (`kCGLPFADoubleBuffer`), `CGLFlushDrawable`
        // (or `super.draw`) MUST be called to present the rendered back buffer to CoreAnimation!
        CGLFlushDrawable(ctx)
        saker_mpv_render_context_report_swap(rctx)
    }
}

/// Native AppKit `NSView` supporting dual GPU backends:
/// 1. **Metal EDR (`CAMetalLayer` + `mpv` `gpu-next` / MoltenVK)** for Apple Silicon XDR HDR10/DoVi.
/// 2. **OpenGL Core (`CAOpenGLLayer` + `vo=libmpv`)** as ultra-stable zero-crash fallback.
/// Includes native Retina scaling, trackpad scroll gestures, drag-and-drop, and right-click menu.
public final class MPVVideoView: NSView {
    public let videoLayer = MPVVideoLayer()
    public let nativePlayerLayer: AVPlayerLayer = {
        let l = AVPlayerLayer()
        l.videoGravity = .resizeAspect
        l.backgroundColor = NSColor.black.cgColor
        l.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        return l
    }()
    public let sampleBufferLayer: AVSampleBufferDisplayLayer = {
        let l = AVSampleBufferDisplayLayer()
        l.videoGravity = .resizeAspect
        l.backgroundColor = NSColor.black.cgColor
        l.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        return l
    }()
    public private(set) var metalLayer = MPVVideoView.makeConfiguredMetalLayer()
    public private(set) var isUsingMetalLayer = false
    public private(set) var isUsingNativeAVLayer = false
    public private(set) var isUsingSampleBufferLayer = false
    public var onFilesDropped: (([URL]) -> Void)?
    public var onDoubleClick: (() -> Void)?
    public var onSingleClick: (() -> Void)?
    public var onScrollVolume: ((Double) -> Void)?
    public var onScrollSeek: ((Double) -> Void)?
    public var contextMenuProvider: (() -> NSMenu)?

    public var metalLayerPointer: Int64 {
        Int64(Int(bitPattern: Unmanaged.passUnretained(metalLayer).toOpaque()))
    }

    public var currentEDRHeadroom: CGFloat {
        if #available(macOS 10.15, *) {
            return window?.screen?.maximumExtendedDynamicRangeColorComponentValue
                ?? NSScreen.main?.maximumExtendedDynamicRangeColorComponentValue
                ?? 1.0
        }
        return 1.0
    }

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setup()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        setup()
    }

    private static func makeConfiguredMetalLayer() -> CAMetalLayer {
        let ml = CAMetalLayer()
        ml.device = MTLCreateSystemDefaultDevice()
        ml.pixelFormat = .rgba16Float
        ml.framebufferOnly = true
        ml.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        ml.backgroundColor = NSColor.black.cgColor
        if #available(macOS 10.15, *) {
            ml.wantsExtendedDynamicRangeContent = true
            ml.colorspace = CGColorSpace(name: CGColorSpace.extendedLinearDisplayP3)
        }
        return ml
    }

    private func setup() {
        wantsLayer = true
        layer = videoLayer
        layerContentsRedrawPolicy = .duringViewResize
        registerForDraggedTypes([.fileURL])
    }

    public override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        syncBackingScale()
    }

    /// Replaces `metalLayer` with a fresh `CAMetalLayer` so an outgoing `gpu-next` / MoltenVK
    /// engine can tear down its swapchain asynchronously on a background thread without colliding
    /// with a newly created renderer session.
    @discardableResult
    public func recycleMetalLayer() -> CAMetalLayer {
        let previous = metalLayer
        metalLayer = MPVVideoView.makeConfiguredMetalLayer()
        if isUsingMetalLayer {
            layer = metalLayer
            syncBackingScale()
        }
        return previous
    }

    public func prepareMetalHostBeforeInit() {
        setRendererMode(useMetal: true)
        if bounds.width < 2 || bounds.height < 2 {
            let scale = window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2.0
            metalLayer.contentsScale = scale
            metalLayer.drawableSize = CGSize(width: 1280.0 * scale, height: 720.0 * scale)
        }
    }

    public func setRendererMode(useMetal: Bool) {
        isUsingNativeAVLayer = false
        isUsingSampleBufferLayer = false
        nativePlayerLayer.player = nil
        isUsingMetalLayer = useMetal
        layer = useMetal ? metalLayer : videoLayer
        syncBackingScale()
    }

    /// Switches this view to Apple-Native Zero-Copy `AVSampleBufferDisplayLayer` (MKV/HEVC/H.264 EDR).
    public func setSampleBufferMode(_ enabled: Bool) {
        isUsingSampleBufferLayer = enabled
        if enabled {
            isUsingNativeAVLayer = false
            isUsingMetalLayer = false
            nativePlayerLayer.player = nil
            layer = sampleBufferLayer
            sampleBufferLayer.frame = bounds
            syncBackingScale()
        } else {
            layer = videoLayer
            syncBackingScale()
        }
    }

    /// Switches this view to Apple-Native Zero-Copy `AVPlayerLayer` (VideoToolbox + Metal/EDR).
    public func setNativeAVPlayer(_ player: AVPlayer?) {
        isUsingSampleBufferLayer = false
        if let player {
            isUsingNativeAVLayer = true
            isUsingMetalLayer = false
            nativePlayerLayer.player = player
            layer = nativePlayerLayer
            nativePlayerLayer.frame = bounds
            syncBackingScale()
        } else {
            isUsingNativeAVLayer = false
            nativePlayerLayer.player = nil
            layer = videoLayer
            syncBackingScale()
        }
    }

    public override func layout() {
        super.layout()
        if isUsingSampleBufferLayer {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            sampleBufferLayer.frame = bounds
            CATransaction.commit()
            return
        }
        if isUsingNativeAVLayer {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            nativePlayerLayer.frame = bounds
            CATransaction.commit()
            return
        }
        syncMetalDrawableSize()
        if !isUsingMetalLayer {
            videoLayer.setNeedsDisplay()
        }
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        syncBackingScale()
    }

    public override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        syncBackingScale()
    }

    private func syncBackingScale() {
        let scale = window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2.0
        videoLayer.contentsScale = scale
        metalLayer.contentsScale = scale
        syncMetalDrawableSize()
        if !isUsingMetalLayer {
            videoLayer.setNeedsDisplay()
        }
    }

    private func syncMetalDrawableSize() {
        let scale = metalLayer.contentsScale > 0 ? metalLayer.contentsScale : 2.0
        let w = max(1.0, (bounds.width * scale).rounded())
        let h = max(1.0, (bounds.height * scale).rounded())
        metalLayer.drawableSize = CGSize(width: w, height: h)
    }

    public override func mouseDown(with event: NSEvent) {
        if event.clickCount == 2 {
            onDoubleClick?()
        } else if event.clickCount == 1 {
            onSingleClick?()
        }
    }

    public override func scrollWheel(with event: NSEvent) {
        let dx = Double(event.scrollingDeltaX)
        let dy = Double(event.scrollingDeltaY)
        if abs(dx) > abs(dy) && abs(dx) > 1.5 {
            // Horizontal two-finger trackpad swipe -> smooth seek
            onScrollSeek?(dx > 0 ? -2.0 : 2.0)
        } else if abs(dy) > 0.8 {
            // Vertical scroll -> smooth volume adjustment
            let step = event.hasPreciseScrollingDeltas ? (dy * 0.25) : (dy * 2.5)
            onScrollVolume?(step)
        }
    }

    public override func menu(for event: NSEvent) -> NSMenu? {
        return contextMenuProvider?()
    }

    public override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        return .copy
    }

    public override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        guard let urls = sender.draggingPasteboard.readObjects(forClasses: [NSURL.self]) as? [URL],
              !urls.isEmpty else {
            return false
        }
        onFilesDropped?(urls)
        return true
    }
}
