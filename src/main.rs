use winit::event::{Event, WindowEvent};
use winit::event_loop::EventLoop;
use winit::window::Window;

use const_str::cstr;

use nalgebra_glm as glm;

use std::ffi::CStr;

use render::Renderer;

mod render;
mod util;

static APP_NAME: &CStr = cstr!("my app");

fn main() {
    let event_loop = EventLoop::new();
    let window = Window::new(&event_loop).unwrap();

    let mut renderer = Renderer::for_window(window);
    let mut frame_count = 0;
    let mut frame_count_time = std::time::SystemTime::now();

    let mut rotation = 0.0;

    event_loop.run(move |event, _, control_flow| match event {
        Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } => {
            control_flow.set_exit();
        }
        Event::WindowEvent {
            event: WindowEvent::KeyboardInput { input, .. },
            ..
        } => {
            if input.virtual_keycode.is_some() {
                rotation += 0.1;
            }
        }
        Event::MainEventsCleared => {
            renderer.draw_frame(glm::vec3(0.0, 0.0, -5.0), rotation);
            if frame_count_time.elapsed().unwrap() > std::time::Duration::new(1, 0) {
                println!("{} FPS", frame_count);
                frame_count = 1;
                frame_count_time = std::time::SystemTime::now();
            } else {
                frame_count += 1;
            }
        }
        _ => (),
    });
}
