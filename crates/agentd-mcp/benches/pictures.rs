//! What one camera frame costs to turn into something a model can look at.
//!
//! Every viewer on the panel pays this per frame, and so does every `see`. `frames/camera.png`
//! is a 360×640 gradient — the shape `mediad` actually serves — so the numbers describe the
//! decode, the bilinear scale and the JPEG encode, not a toy.

use std::hint::black_box;

use agentd_mcp::vision::shrink_png;

const CAMERA: &[u8] = include_bytes!("frames/camera.png");

fn main() {
    divan::main();
}

#[divan::bench(args = [320, 480, 640])]
fn panel_frame(width: u32) -> usize {
    let image = shrink_png(black_box(CAMERA), width, false).expect("the fixture decodes");
    image.bytes.len()
}

#[divan::bench]
fn degraded_frame() -> usize {
    let image = shrink_png(black_box(CAMERA), 480, true).expect("the fixture decodes");
    image.bytes.len()
}
