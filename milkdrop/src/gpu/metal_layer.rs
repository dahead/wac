//! macOS: build the `CAMetalLayer` that wgpu presents into, without going
//! through `raw-window-metal`.
//!
//! `raw-window-metal` — which wgpu-hal normally uses to turn an `NSView` into
//! a Metal surface — registers an Objective-C class named `RawWindowMetalLayer`
//! (a `CAMetalLayer` subclass that KVO-observes its super layer). The ObjC
//! runtime is process-global and class names in it are unique, but the crate is
//! linked statically into *both* the host binary (`wac` → `render` → wgpu) and
//! this plugin cdylib (→ wgpu). The host registers the class while setting up
//! its skin renderer; whichever copy registers second panics. Because that
//! happens behind the plugin's `extern "C"` boundary the panic cannot unwind,
//! so it aborts the whole process instead of falling back to softbuffer.
//!
//! The plugin therefore attaches a plain, *unsubclassed* `CAMetalLayer` itself
//! and hands wgpu the layer directly. Nothing is registered, so nothing can
//! clash. The bounds/scale tracking the observer subclass would have done via
//! KVO happens in [`MetalLayer::sync`], driven by the host's `resize` calls.

use core::ffi::c_void;
use core::ptr::NonNull;

use objc2::MainThreadMarker;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_quartz_core::{CALayer, CAMetalLayer};

/// The `CAMetalLayer` wgpu renders into, kept alive for as long as the surface.
pub(crate) struct MetalLayer {
    layer: Retained<CAMetalLayer>,
    /// The view's root layer, whose bounds and scale factor we mirror. `None`
    /// when the view's own root layer already was a `CAMetalLayer` (an
    /// `MTKView`-style view), in which case we render into it and AppKit keeps
    /// it sized for us.
    root: Option<Retained<CALayer>>,
}

impl std::fmt::Debug for MetalLayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MetalLayer")
            .field("sublayer", &self.root.is_some())
            .finish_non_exhaustive()
    }
}

impl MetalLayer {
    /// Make `ns_view` layer-backed and return the `CAMetalLayer` to draw into.
    ///
    /// # Safety
    ///
    /// `ns_view` must point to a valid, live `NSView`.
    pub(crate) unsafe fn from_ns_view(ns_view: NonNull<c_void>) -> Result<Self, String> {
        // AppKit is main-thread-only. The host calls `init`/`resize` from the
        // winit event loop, so this holds; report rather than panic if it ever
        // stops holding, since a panic here would abort the host.
        if MainThreadMarker::new().is_none() {
            return Err("NSView touched off the main thread".into());
        }
        // SAFETY: the caller guarantees a valid `NSView` pointer.
        let view: &AnyObject = unsafe { ns_view.cast().as_ref() };
        // SAFETY: `-[NSView setWantsLayer:]` takes a BOOL and makes the view
        // layer-backed, which is what gives us a root layer to attach to.
        let _: () = unsafe { msg_send![view, setWantsLayer: true] };
        // SAFETY: `-[NSView layer]` returns an optional `CALayer`.
        let root: Option<Retained<CALayer>> = unsafe { msg_send![view, layer] };
        let root = root.ok_or("the view would not become layer-backed")?;

        // A view whose root layer is already a CAMetalLayer can be rendered
        // into directly — nesting a second one would just cost a composite.
        let root = match root.downcast::<CAMetalLayer>() {
            Ok(layer) => return Ok(Self { layer, root: None }),
            Err(root) => root,
        };

        let this = Self {
            layer: CAMetalLayer::new(),
            root: Some(root),
        };
        // Size it before it becomes visible, so the first frame is not stretched.
        this.sync();
        if let Some(root) = &this.root {
            root.addSublayer(&this.layer);
        }
        Ok(this)
    }

    /// Mirror the root layer's bounds and scale factor onto our sublayer.
    ///
    /// Sublayers do not inherit either from their super layer, which is the
    /// only reason `raw-window-metal` needs its KVO observer subclass. The
    /// plugin gets an explicit `resize` from the host on every window change,
    /// so it can just copy the values across at that point instead.
    ///
    /// `drawableSize` is left alone: wgpu sets it from the surface config.
    pub(crate) fn sync(&self) {
        let Some(root) = &self.root else { return };
        self.layer.setContentsScale(root.contentsScale());
        self.layer.setFrame(root.bounds());
    }

    /// Pointer to the layer, for `SurfaceTargetUnsafe::CoreAnimationLayer`.
    /// Valid for as long as `self` is.
    pub(crate) fn as_ptr(&self) -> *mut c_void {
        Retained::as_ptr(&self.layer) as *mut c_void
    }
}
