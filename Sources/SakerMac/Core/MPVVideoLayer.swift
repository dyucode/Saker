import AppKit
import QuartzCore
import Metal
import OpenGL.GL3
import CMPV

private func mpvLayerUpdateCallback(_ ctx: UnsafeMutableRawPointer?) {
    guard let ctx else { return }
    let layer = Unmanaged<MPVVideoLayer>.fromOpaque(ctx).takeUnretainedValue()
    layer.scheduleRedraw()
}

/// Native macOS CoreAnimation OpenGL Layer driven by `libmpv` `mpv_render_context`
/// (IINA architecture with proper `CGLLockContext` + Retina `contentsScale` + safe context-bound teardown).
public final class MPVVideoLayer: CAOpenGLLayer {
    private var mpvHandle: OpaquePointer?
    private var renderContext: OpaquePointer?
    private var activeCGLContext: CGLContextObj?
    private let renderLock = NSLock()
    private var isTornDown = false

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
        backgroundColor = NSColor(red: 0.03, green: 0.04, blue: 0.06, alpha: 1.0).cgColor
        if #available(macOS 10.15, *) {
            wantsExtendedDynamicRangeContent = true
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
        renderLock.lock()
        isTornDown = true
        let ctx = renderContext
        let glCtx = activeCGLContext
        renderContext = nil
        activeCGLContext = nil
        mpvHandle = nil
        renderLock.unlock()

        if let ctx {
            saker_mpv_render_context_set_update_callback(ctx, nil, nil)
            // CRITICAL: `mpv_render_context_free` MUST execute with the OpenGL context current!
            if let glCtx {
                CGLLockContext(glCtx)
                CGLSetCurrentContext(glCtx)
                saker_mpv_render_context_free(ctx)
                CGLSetCurrentContext(nil)
                CGLUnlockContext(glCtx)
            } else {
                saker_mpv_render_context_free(ctx)
            }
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
        let attrs: [CGLPixelFormatAttribute] = [
            kCGLPFAOpenGLProfile, CGLPixelFormatAttribute(kCGLOGLPVersion_3_2_Core.rawValue),
            kCGLPFAAccelerated,
            kCGLPFADoubleBuffer,
            kCGLPFAAllowOfflineRenderers,
            kCGLPFASupportsAutomaticGraphicsSwitching,
            CGLPixelFormatAttribute(0)
        ]
        var pix: CGLPixelFormatObj?
        var npix: GLint = 0
        var err = CGLChoosePixelFormat(attrs, &pix, &npix)
        if err != kCGLNoError || pix == nil {
            let fallback: [CGLPixelFormatAttribute] = [
                kCGLPFAOpenGLProfile, CGLPixelFormatAttribute(kCGLOGLPVersion_3_2_Core.rawValue),
                kCGLPFADoubleBuffer,
                CGLPixelFormatAttribute(0)
            ]
            err = CGLChoosePixelFormat(fallback, &pix, &npix)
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
        CGLLockContext(ctx)
        defer { CGLUnlockContext(ctx) }
        CGLSetCurrentContext(ctx)

        renderLock.lock()
        if isTornDown {
            renderLock.unlock()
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
        let rctx = renderContext
        renderLock.unlock()

        guard let rctx else {
            glClearColor(0.03, 0.04, 0.06, 1.0)
            glClear(GLbitfield(GL_COLOR_BUFFER_BIT))
            glFlush()
            return
        }

        _ = saker_mpv_render_context_update(rctx)

        var fbo: GLint = 0
        glGetIntegerv(GLenum(GL_DRAW_FRAMEBUFFER_BINDING), &fbo)

        let scale = contentsScale > 0 ? contentsScale : 2.0
        let pixelW = max(1, Int32((bounds.width * scale).rounded()))
        let pixelH = max(1, Int32((bounds.height * scale).rounded()))

        _ = saker_mpv_render_context_render_gl(rctx, fbo, pixelW, pixelH, true)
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
    public let metalLayer = CAMetalLayer()
    public private(set) var isUsingMetalLayer = false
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

    private func setup() {
        metalLayer.device = MTLCreateSystemDefaultDevice()
        metalLayer.pixelFormat = .rgba16Float
        metalLayer.framebufferOnly = true
        metalLayer.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        metalLayer.backgroundColor = NSColor(red: 0.03, green: 0.04, blue: 0.06, alpha: 1.0).cgColor
        if #available(macOS 10.15, *) {
            metalLayer.wantsExtendedDynamicRangeContent = true
            metalLayer.colorspace = CGColorSpace(name: CGColorSpace.extendedLinearDisplayP3)
        }

        wantsLayer = true
        layer = videoLayer
        layerContentsRedrawPolicy = .duringViewResize
        registerForDraggedTypes([.fileURL])
    }

    public func setRendererMode(useMetal: Bool) {
        isUsingMetalLayer = useMetal
        layer = useMetal ? metalLayer : videoLayer
        syncBackingScale()
    }

    public override func layout() {
        super.layout()
        syncMetalDrawableSize()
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
