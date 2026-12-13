import AppKit
import QuartzCore
import OpenGL.GL3
import CMPV

private func mpvLayerUpdateCallback(_ ctx: UnsafeMutableRawPointer?) {
    guard let ctx else { return }
    let layer = Unmanaged<MPVVideoLayer>.fromOpaque(ctx).takeUnretainedValue()
    layer.scheduleRedraw()
}

/// Native macOS CoreAnimation OpenGL Layer driven by `libmpv` `mpv_render_context`
/// (the exact battle-tested zero-glitch compositing architecture used by IINA).
public final class MPVVideoLayer: CAOpenGLLayer {
    private var mpvHandle: OpaquePointer?
    private var renderContext: OpaquePointer?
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
        renderContext = nil
        mpvHandle = nil
        renderLock.unlock()

        if let ctx {
            saker_mpv_render_context_set_update_callback(ctx, nil, nil)
            saker_mpv_render_context_free(ctx)
        }
    }

    fileprivate func scheduleRedraw() {
        DispatchQueue.main.async { [weak self] in
            guard let self, !self.isTornDown else { return }
            self.setNeedsDisplay()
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
        CGLSetCurrentContext(ctx)

        renderLock.lock()
        if isTornDown {
            renderLock.unlock()
            return
        }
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
        saker_mpv_render_context_report_swap(rctx)
    }
}

/// Native AppKit `NSView` hosting `MPVVideoLayer` directly inside CoreAnimation's visual tree,
/// so floating `NSVisualEffectView` HUD controls, sidebars, and Traffic Lights composite cleanly on top.
public final class MPVVideoView: NSView {
    public let videoLayer = MPVVideoLayer()
    public var onFilesDropped: (([URL]) -> Void)?
    public var onDoubleClick: (() -> Void)?
    public var onSingleClick: (() -> Void)?

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer = videoLayer
        registerForDraggedTypes([.fileURL])
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        wantsLayer = true
        layer = videoLayer
        registerForDraggedTypes([.fileURL])
    }

    public override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        if let scale = window?.backingScaleFactor {
            videoLayer.contentsScale = scale
            videoLayer.setNeedsDisplay()
        }
    }

    public override func mouseDown(with event: NSEvent) {
        if event.clickCount == 2 {
            onDoubleClick?()
        } else if event.clickCount == 1 {
            onSingleClick?()
        }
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
