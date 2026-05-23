//! wgpu rendering (phase: Canvas, then Facade).
//!
//! Owns the wgpu surface/pipeline and the sprite batcher that blits skin sprites
//! each frame. Configured for frameless, transparent windows on Wayland.
