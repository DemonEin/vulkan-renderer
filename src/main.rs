use winit::event::VirtualKeyCode;
use winit::event::{DeviceEvent, Event, WindowEvent};
use winit::event_loop::EventLoop;
use winit::window::Window;

use winit_input_helper::WinitInputHelper;

use const_str::cstr;

use nalgebra_glm as glm;

use std::ffi::CStr;

use render::Renderer;

mod render;
mod util;

static APP_NAME: &CStr = cstr!("my app");

fn main() {
    let event_loop = EventLoop::new();
    let mut input_helper = WinitInputHelper::new();
    let window = Window::new(&event_loop).unwrap();
    // window.set_cursor_grab(winit::window::CursorGrabMode::Confined);
    window.set_cursor_visible(false);

    let mut renderer = Renderer::for_window(window);
    let mut frame_count = 0;
    let mut frame_count_time = std::time::SystemTime::now();

    let mut camera_position = glm::vec3(0.0, 0.0, 0.0);
    let mut camera_horizontal_rotation: f32 = 0.0;
    let mut camera_vertical_rotation: f32 = 0.0;
    let mut camera_rotation: glm::Quat = glm::quat_identity();

    let mut last_update_time = std::time::SystemTime::now();

    let mut mouse_delta = (0.0, 0.0);

    event_loop.run(move |event, _, control_flow| {
        match event {
            // winit input helper can take this event and return if
            // close is requested
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                control_flow.set_exit();
            }
            Event::DeviceEvent {
                event: DeviceEvent::MouseMotion { delta },
                ..
            } => {
                mouse_delta.0 += delta.0;
                mouse_delta.1 += delta.1;
            }
            _ => (),
        };

        if input_helper.update(&event) {
            let now = std::time::SystemTime::now();
            let delta_time = now.duration_since(last_update_time).unwrap().as_secs_f32();
            last_update_time = now;

            let mut camera_translation = glm::vec3(0.0, 0.0, 0.0);
            if input_helper.key_held(VirtualKeyCode::T) {
                // camera_rotation += 0.001
                camera_translation[0] += 1.0;
            }
            if input_helper.key_held(VirtualKeyCode::R) {
                camera_translation[0] -= 1.0;
            }
            if input_helper.key_held(VirtualKeyCode::F) {
                camera_translation[2] -= 1.0;
            }
            if input_helper.key_held(VirtualKeyCode::S) {
                camera_translation[2] += 1.0;
            }
            camera_position += glm::vec4_to_vec3(
                &(glm::quat_to_mat4(&camera_rotation) * glm::vec3_to_vec4(&camera_translation)),
            ) * delta_time;

            camera_horizontal_rotation -= 0.002 * mouse_delta.0 as f32;
            camera_vertical_rotation -= 0.002 * mouse_delta.1 as f32;
            camera_rotation = glm::quat_rotate(
                &glm::quat_angle_axis(camera_horizontal_rotation, &glm::vec3(0.0, 1.0, 0.0)),
                camera_vertical_rotation,
                &glm::vec3(1.0, 0.0, 0.0),
            );

            renderer.draw_frame(&camera_position, &camera_rotation);

            if frame_count_time.elapsed().unwrap() > std::time::Duration::new(1, 0) {
                println!("{} FPS", frame_count);
                frame_count = 1;
                frame_count_time = std::time::SystemTime::now();
            } else {
                frame_count += 1;
            }

            mouse_delta = (0.0, 0.0);
        }
    });
}
