use raw_window_handle::HasRawDisplayHandle;
use raw_window_handle::HasRawWindowHandle;
use winit::window::Window;

use const_str::cstr;
use memoffset::offset_of;

use ash::extensions::khr;
use ash::vk;

use glm::Mat4;
use nalgebra_glm as glm;

use image::io::Reader as ImageReader;

use std::ffi::c_char;

use crate::util::const_into;
use crate::APP_NAME;

pub struct Renderer {
    // TODO make not pub
    pub window: Window,
    #[allow(dead_code)]
    entry: ash::Entry,
    instance: ash::Instance,
    physical_device: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
    surface_loader: khr::Surface,
    surface: vk::SurfaceKHR,
    surface_format: vk::SurfaceFormatKHR,
    swapchain_loader: khr::Swapchain,
    swapchain: Swapchain,
    framebuffers: Vec<vk::Framebuffer>,
    command_pool: vk::CommandPool,
    render_pass: vk::RenderPass,
    pipeline_layout: vk::PipelineLayout,
    graphics_pipeline: vk::Pipeline,
    frame_recordings: [FrameRecording; const_into(Renderer::FRAME_RECORDINGS_COUNT)],
    current_frame_recording: usize,
    vertex_buffer: VertexBuffer,
    index_buffer: IndexBuffer,
    descriptor_set_layout: vk::DescriptorSetLayout,
    descriptor_pool: vk::DescriptorPool,
    texture_image: Image,
    texture_image_view: vk::ImageView,
    texture_sampler: vk::Sampler,
    depth_image: Image,
    depth_image_view: vk::ImageView,
}

impl Renderer {
    const FRAME_RECORDINGS_COUNT: u16 = 2;

    pub fn for_window(window: Window) -> Self {
        let entry: ash::Entry = ash::Entry::linked();

        let display_handle = window.raw_display_handle();
        let window_handle = window.raw_window_handle();
        let required_extensions = ash_window::enumerate_required_extensions(display_handle)
            .unwrap()
            .to_vec();

        let instance =
            create_instance(&entry, &required_extensions).expect("instance create failed");

        let surface = unsafe {
            ash_window::create_surface(&entry, &instance, display_handle, window_handle, None)
                .unwrap()
        };

        let physical_device = pick_physical_device(&instance).expect("pick_physical_device failed");
        let queue_family_index = find_queue_family_index(&instance, &physical_device)
            .expect("failed to get queue family index");
        let device =
            create_logical_device(&instance, &physical_device, queue_family_index).unwrap();
        let queue = unsafe { device.get_device_queue(0, 0) };

        let surface_loader = khr::Surface::new(&entry, &instance);

        // TODO recreate swapchain with this
        let surface_format = get_surface_format(&surface_loader, physical_device, surface).unwrap();

        let swapchain_loader = ash::extensions::khr::Swapchain::new(&instance, &device);

        let depth_format = get_depth_format(&instance, physical_device);

        let render_pass = create_render_pass(&device, surface_format.format, depth_format);

        let surface_capabilities =
            get_surface_capabilities(&surface_loader, physical_device, surface);

        let extent = get_extent(surface_capabilities, &window);

        let swapchain = Swapchain::new(
            &device,
            &swapchain_loader,
            surface,
            surface_format,
            extent,
            surface_capabilities,
        );

        let uniform_buffers: [_; const_into(Self::FRAME_RECORDINGS_COUNT)] =
            std::array::from_fn(|_| UniformBuffer::new(&instance, &device, physical_device));

        let descriptor_set_layout = create_descriptor_set_layout(&device);
        let descriptor_pool = create_descriptor_pool(&device, Self::FRAME_RECORDINGS_COUNT.into());
        let descriptor_sets = create_descriptor_sets(
            &device,
            descriptor_pool,
            descriptor_set_layout,
            Self::FRAME_RECORDINGS_COUNT.into(),
        );

        // the tut calls this section createGraphicsPipeline

        // using OUT_DIR here can cause recompilation when running the build script, I think anyway
        let vertex_shader_code = std::fs::read(concat!(env!("OUT_DIR"), "/shader.vert")).unwrap();
        let fragment_shader_code = std::fs::read(concat!(env!("OUT_DIR"), "/shader.frag")).unwrap();
        let vertex_shader_code = bytes_to_u32_slice(vertex_shader_code.as_slice()).unwrap();
        let fragment_shader_code = bytes_to_u32_slice(fragment_shader_code.as_slice()).unwrap();

        let vertex_shader_module = create_shader_module(&device, vertex_shader_code);
        let fragment_shader_module = create_shader_module(&device, fragment_shader_code);

        let vertex_shader_stage_info = vk::PipelineShaderStageCreateInfo {
            stage: vk::ShaderStageFlags::VERTEX,
            module: vertex_shader_module,
            p_name: cstr!("main").as_ptr(),
            ..Default::default()
        };

        let fragment_shader_stage_info = vk::PipelineShaderStageCreateInfo {
            stage: vk::ShaderStageFlags::FRAGMENT,
            module: fragment_shader_module,
            p_name: cstr!("main").as_ptr(),
            ..Default::default()
        };

        let shader_stages = [vertex_shader_stage_info, fragment_shader_stage_info];

        let dynamic_states = vec![vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];

        let dynamic_state = vk::PipelineDynamicStateCreateInfo {
            p_dynamic_states: dynamic_states.as_ptr(),
            dynamic_state_count: dynamic_states.len() as u32,
            ..Default::default()
        };

        let vertex_binding_descriptions = [Vertex::get_binding_description()];
        let vertex_attribute_descriptions = Vertex::get_attribute_descriptions();

        let vertex_input_info = vk::PipelineVertexInputStateCreateInfo {
            p_vertex_binding_descriptions: vertex_binding_descriptions.as_ptr(),
            vertex_binding_description_count: vertex_binding_descriptions.len().try_into().unwrap(),
            p_vertex_attribute_descriptions: vertex_attribute_descriptions.as_ptr(),
            vertex_attribute_description_count: vertex_attribute_descriptions
                .len()
                .try_into()
                .unwrap(),
            ..Default::default()
        };

        let input_assembly = vk::PipelineInputAssemblyStateCreateInfo {
            topology: vk::PrimitiveTopology::TRIANGLE_LIST,
            primitive_restart_enable: vk::FALSE,
            ..Default::default()
        };

        let viewport_state = vk::PipelineViewportStateCreateInfo {
            viewport_count: 1,
            scissor_count: 1,
            ..Default::default()
        };

        let rasterizer_create_info = vk::PipelineRasterizationStateCreateInfo {
            depth_clamp_enable: vk::FALSE,
            rasterizer_discard_enable: vk::FALSE,
            polygon_mode: vk::PolygonMode::FILL,
            line_width: 1.0,
            cull_mode: vk::CullModeFlags::BACK,
            front_face: vk::FrontFace::CLOCKWISE,
            //front_face: vk::FrontFace::COUNTER_CLOCKWISE,
            depth_bias_enable: vk::FALSE,
            ..Default::default()
        };

        // rasterization multisampling would go here

        let color_blend_attachment = vk::PipelineColorBlendAttachmentState {
            color_write_mask: vk::ColorComponentFlags::R
                | vk::ColorComponentFlags::G
                | vk::ColorComponentFlags::B
                | vk::ColorComponentFlags::A,
            blend_enable: vk::FALSE,
            ..Default::default()
        };

        let color_blending = vk::PipelineColorBlendStateCreateInfo {
            logic_op_enable: vk::FALSE,
            attachment_count: 1,
            p_attachments: &color_blend_attachment,
            ..Default::default()
        };

        let pipeline_layout = create_pipeline_layout(&device, &[descriptor_set_layout]);

        let multisample_create_info = vk::PipelineMultisampleStateCreateInfo {
            rasterization_samples: vk::SampleCountFlags::TYPE_1,
            ..Default::default()
        };

        let depth_stencil = vk::PipelineDepthStencilStateCreateInfo {
            depth_test_enable: true as vk::Bool32,
            depth_write_enable: true as vk::Bool32,
            depth_compare_op: vk::CompareOp::LESS,
            depth_bounds_test_enable: false as vk::Bool32,
            stencil_test_enable: false as vk::Bool32,
            ..Default::default()
        };

        let pipeline_info = vk::GraphicsPipelineCreateInfo {
            stage_count: 2,
            p_stages: shader_stages.as_ptr(),
            p_vertex_input_state: &vertex_input_info,
            p_input_assembly_state: &input_assembly,
            p_viewport_state: &viewport_state,
            p_rasterization_state: &rasterizer_create_info,
            p_multisample_state: &multisample_create_info,
            p_depth_stencil_state: &depth_stencil,
            p_color_blend_state: &color_blending,
            p_dynamic_state: &dynamic_state,
            layout: pipeline_layout,
            render_pass,
            subpass: 0,
            // base pipeline stuff
            ..Default::default()
        };

        let graphics_pipeline = unsafe {
            device.create_graphics_pipelines(vk::PipelineCache::null(), &[pipeline_info], None)
        }
        .unwrap()[0];

        unsafe {
            device.destroy_shader_module(vertex_shader_module, None);
            device.destroy_shader_module(fragment_shader_module, None);
        }

        let command_pool = create_command_pool(&device, queue_family_index);

        let texture_image = create_texture_image(&instance, &device, queue, command_pool, physical_device);
        let texture_image_view = create_texture_image_view(&device, texture_image.handle);
        let texture_sampler = create_texture_sampler(&instance, physical_device, &device);

        configure_descriptor_sets(&device, &descriptor_sets, &uniform_buffers, texture_image_view, texture_sampler);

        let vertex_buffer =
            VertexBuffer::new(&instance, &device, physical_device, command_pool, queue);

        let index_buffer =
            IndexBuffer::new(&instance, &device, physical_device, command_pool, queue);

        let command_buffers =
            create_command_buffers(&device, command_pool, Self::FRAME_RECORDINGS_COUNT.into());

        let mut uniform_buffers_iter = uniform_buffers.into_iter();
        let frame_recordings = std::array::from_fn(|index| FrameRecording {
            command_buffer: command_buffers[index],
            image_available_semaphore: create_semaphore(&device),
            render_finished_semaphore: create_semaphore(&device),
            in_flight_fence: create_fence(&device, true),
            uniform_buffer: uniform_buffers_iter.next().unwrap(),
            descriptor_set: descriptor_sets[index],
        });

        let depth_image = Image::new(&instance, &device, physical_device, swapchain.extent.width, swapchain.extent.height, depth_format, vk::ImageTiling::OPTIMAL,
                               vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT, vk::MemoryPropertyFlags::DEVICE_LOCAL);
        let depth_image_view = create_image_view(&device, depth_image.handle, depth_format, vk::ImageAspectFlags::DEPTH);

        let framebuffers = create_framebuffers(&device, &swapchain.image_views, depth_image_view, render_pass, extent);

        Self {
            window,
            entry,
            instance,
            physical_device,
            device,
            queue,
            surface_loader,
            surface,
            swapchain_loader,
            surface_format,
            swapchain,
            framebuffers,
            command_pool,
            render_pass,
            pipeline_layout,
            graphics_pipeline,
            frame_recordings,
            current_frame_recording: 0,
            vertex_buffer,
            index_buffer,
            descriptor_set_layout,
            descriptor_pool,
            texture_image,
            texture_image_view,
            texture_sampler,
            depth_image,
            depth_image_view,
        }
    }

    pub fn draw_frame(&mut self, camera_position: &glm::Vec3, camera_rotation: &glm::Quat) {
        // TODO investigate vulkan push constants

        let mut projection = glm::perspective_rh_zo(
            self.swapchain.extent.width as f32 / self.swapchain.extent.height as f32,
            std::f32::consts::FRAC_PI_2,
            0.01,
            10.0,
        );
        // to convert to vulkan framebuffer coordinates
        projection[(1, 1)] *= -1.0;

        let ubo = UniformBufferObject {
            model: AlignedMat4(glm::translation(&glm::vec3(0.0, 0.0, 0.0))),
            // TODO make simpler
            view: AlignedMat4(
                glm::quat_to_mat4(&glm::quat_inverse(camera_rotation))
                    * glm::translation(&-camera_position),
            ),
            projection: AlignedMat4(projection),
        };
        self.write_ubo(ubo);

        unsafe {
            let frame_recording = &self.frame_recordings[self.current_frame_recording];

            self.device
                .wait_for_fences(&[frame_recording.in_flight_fence], true, u64::MAX)
                .unwrap();

            let next_image_index = match self.swapchain_loader.acquire_next_image(
                self.swapchain.handle,
                u64::MAX,
                frame_recording.image_available_semaphore,
                vk::Fence::null(),
            ) {
                Ok((index, _)) => index,
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    self.recreate_swapchain();
                    return;
                }
                Err(_) => panic!(),
            };

            // this should only be done once it is known that work will be submitted
            self.device
                .reset_fences(&[frame_recording.in_flight_fence])
                .unwrap();

            self.device
                .reset_command_buffer(
                    frame_recording.command_buffer,
                    vk::CommandBufferResetFlags::empty(),
                )
                .unwrap();

            self.record_command_buffer(self.framebuffers[next_image_index as usize]);

            let submit_info = vk::SubmitInfo {
                p_wait_semaphores: &frame_recording.image_available_semaphore,
                wait_semaphore_count: 1,
                p_wait_dst_stage_mask: &vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                p_command_buffers: &frame_recording.command_buffer,
                command_buffer_count: 1,
                p_signal_semaphores: &frame_recording.render_finished_semaphore,
                signal_semaphore_count: 1,
                ..Default::default()
            };

            self.device
                .queue_submit(self.queue, &[submit_info], frame_recording.in_flight_fence)
                .unwrap();

            let present_info = vk::PresentInfoKHR {
                p_wait_semaphores: &frame_recording.render_finished_semaphore,
                wait_semaphore_count: 1,
                p_swapchains: &self.swapchain.handle,
                swapchain_count: 1,
                p_image_indices: &next_image_index,
                ..Default::default()
            };

            match self
                .swapchain_loader
                .queue_present(self.queue, &present_info)
            {
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => self.recreate_swapchain(),
                Err(_) => panic!(),
                Ok(_) => (),
            }

            self.current_frame_recording =
                (self.current_frame_recording + 1) % usize::from(Self::FRAME_RECORDINGS_COUNT);
        }
    }

    fn record_command_buffer(&self, framebuffer: vk::Framebuffer) {
        unsafe {
            let frame_recording = &self.frame_recordings[self.current_frame_recording];
            let command_buffer = frame_recording.command_buffer;
            let extent = self.swapchain.extent;

            let buffer_begin_info = vk::CommandBufferBeginInfo::default();
            self.device
                .begin_command_buffer(command_buffer, &buffer_begin_info)
                .unwrap();

            let clear_values = [vk::ClearValue {
                                    color: vk::ClearColorValue {
                                        float32: [0.0, 0.0, 0.0, 1.0],
                                    },
                                },
                                vk::ClearValue { 
                                    depth_stencil: vk::ClearDepthStencilValue { depth: 1.0, stencil: 0 },
                                },
            ];
            let render_pass_begin_info = vk::RenderPassBeginInfo {
                render_pass: self.render_pass,
                framebuffer,
                render_area: vk::Rect2D {
                    offset: vk::Offset2D::default(),
                    extent,
                },
                clear_value_count: clear_values.len().try_into().unwrap(),
                p_clear_values: clear_values.as_ptr(),
                ..Default::default()
            };

            self.device.cmd_begin_render_pass(
                command_buffer,
                &render_pass_begin_info,
                vk::SubpassContents::INLINE,
            );

            self.device.cmd_bind_pipeline(
                command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.graphics_pipeline,
            );

            let viewports = [vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: extent.width as f32,
                height: extent.height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }];
            self.device.cmd_set_viewport(command_buffer, 0, &viewports);

            let scissors = [vk::Rect2D {
                offset: vk::Offset2D::default(),
                extent,
            }];
            self.device.cmd_set_scissor(command_buffer, 0, &scissors);

            // these must be the same size
            let vertex_buffers = [self.vertex_buffer.buffer.handle];
            let offsets = [0];
            debug_assert!(vertex_buffers.len() == offsets.len());

            self.device
                .cmd_bind_vertex_buffers(command_buffer, 0, &vertex_buffers, &offsets);

            self.device.cmd_bind_index_buffer(
                command_buffer,
                self.index_buffer.buffer.handle,
                0,
                vk::IndexType::UINT16,
            );

            // I think this is the right spot
            self.device.cmd_bind_descriptor_sets(
                command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline_layout,
                0,
                &[frame_recording.descriptor_set],
                &[],
            );

            self.device.cmd_draw_indexed(
                command_buffer,
                VERTEX_INDICES.len().try_into().unwrap(),
                1,
                0,
                0,
                0,
            );

            self.device.cmd_end_render_pass(command_buffer);

            self.device.end_command_buffer(command_buffer).unwrap();
        };
    }

    pub fn write_ubo(&mut self, ubo: UniformBufferObject) {
        unsafe {
            self.frame_recordings[self.current_frame_recording]
                .uniform_buffer
                .ptr
                .write(ubo);
        }
    }

    // TODO make this not stop all rendering, see the paragraph above the
    // "Suboptimal or out-of-date swap chain" header in the Swap chain recreation
    // section
    // TODO make this query new surface properties as required on
    // https://registry.khronos.org/vulkan/specs/1.3-extensions/man/html/VkResult.html
    // consider "Handling resizes explicity" section in tutorial
    // consider "Handling minimization" section in tutorial
    fn recreate_swapchain(&mut self) {
        // only destroy when we know we will create a new one
        let surface_capabilities =
            get_surface_capabilities(&self.surface_loader, self.physical_device, self.surface);

        let extent = get_extent(surface_capabilities, &self.window);

        if extent.width == 0 && extent.height == 0 {
            // TODO this leads to spinning; could pause rendering until the window is no longer
            // minimized
            return;
        }

        unsafe {
            // TODO make waiting less coarse
            self.device.device_wait_idle().unwrap();
            self.swapchain.destroy(&self.device, &self.swapchain_loader);

            // TODO deduplicate with code in Renderer::drop()
            for framebuffer in &self.framebuffers {
                self.device.destroy_framebuffer(*framebuffer, None);
            }

            self.device.destroy_image_view(self.depth_image_view, None);
            self.depth_image.destroy(&self.device);

        }

        self.swapchain = Swapchain::new(
            &self.device,
            &self.swapchain_loader,
            self.surface,
            self.surface_format,
            extent,
            surface_capabilities,
        );
        
        // TODO consider not recalculating depth format
        let depth_format = get_depth_format(&self.instance, self.physical_device);
        self.depth_image = Image::new(&self.instance, &self.device, self.physical_device, self.swapchain.extent.width, self.swapchain.extent.height, depth_format, vk::ImageTiling::OPTIMAL,
                               vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT, vk::MemoryPropertyFlags::DEVICE_LOCAL);
        self.depth_image_view = create_image_view(&self.device, self.depth_image.handle, depth_format, vk::ImageAspectFlags::DEPTH);

        self.framebuffers = create_framebuffers(&self.device, &self.swapchain.image_views, self.depth_image_view, self.render_pass, extent);
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            // could not block on this until later, could be less coarse
            self.device.device_wait_idle().unwrap();

            self.vertex_buffer.destroy(&self.device);
            self.index_buffer.destroy(&self.device);

            for frame_recording in &mut self.frame_recordings {
                frame_recording.destroy_all_but_pooled(&self.device);
            }

            for framebuffer in &self.framebuffers {
                self.device.destroy_framebuffer(*framebuffer, None);
            }

            self.swapchain.destroy(&self.device, &self.swapchain_loader);

            self.device.destroy_sampler(self.texture_sampler, None);
            self.device.destroy_image_view(self.texture_image_view, None);
            self.texture_image.destroy(&self.device);

            // TODO consider making depth objects part of Swapchain struct
            self.device.destroy_image_view(self.depth_image_view, None);
            self.depth_image.destroy(&self.device);

            self.device.destroy_pipeline(self.graphics_pipeline, None);
            self.device
                .destroy_pipeline_layout(self.pipeline_layout, None);

            // this destroys descriptor sets
            self.device
                .destroy_descriptor_pool(self.descriptor_pool, None);
            self.device
                .destroy_descriptor_set_layout(self.descriptor_set_layout, None);

            self.device.destroy_render_pass(self.render_pass, None);

            // this frees command buffers
            self.device.destroy_command_pool(self.command_pool, None);

            self.device.destroy_device(None);

            self.surface_loader.destroy_surface(self.surface, None);

            self.instance.destroy_instance(None);
        }
    }
}

struct Swapchain {
    handle: vk::SwapchainKHR,
    extent: vk::Extent2D,
    image_views: Vec<vk::ImageView>,
}

impl Swapchain {
    #[allow(clippy::too_many_arguments)]
    fn new(
        device: &ash::Device,
        swapchain_loader: &khr::Swapchain,
        surface: vk::SurfaceKHR,
        surface_format: vk::SurfaceFormatKHR,
        extent: vk::Extent2D,
        surface_capabilities: vk::SurfaceCapabilitiesKHR,
    ) -> Self {
        let handle = create_swapchain(
            swapchain_loader,
            surface,
            extent,
            surface_capabilities,
            surface_format,
        );

        let swapchain_images = unsafe { swapchain_loader.get_swapchain_images(handle).unwrap() };
        let image_views = create_image_views(device, swapchain_images, surface_format.format);

        Self {
            handle,
            extent,
            image_views,
        }
    }

    unsafe fn destroy(&mut self, device: &ash::Device, loader: &khr::Swapchain) {
        for image_view in &self.image_views {
            device.destroy_image_view(*image_view, None);
        }

        loader.destroy_swapchain(self.handle, None);
    }
}

struct FrameRecording {
    command_buffer: vk::CommandBuffer,
    in_flight_fence: vk::Fence,
    image_available_semaphore: vk::Semaphore,
    render_finished_semaphore: vk::Semaphore,
    uniform_buffer: UniformBuffer,
    descriptor_set: vk::DescriptorSet,
}

impl FrameRecording {
    // this doesn't free the command buffer and descriptor set (which
    // will be destroyed when their respective pool is destroyed) so
    // callers need to make sure that is done
    unsafe fn destroy_all_but_pooled(&mut self, device: &ash::Device) {
        device.destroy_semaphore(self.render_finished_semaphore, None);
        device.destroy_semaphore(self.image_available_semaphore, None);
        device.destroy_fence(self.in_flight_fence, None);
        self.uniform_buffer.destroy(device);
    }
}

struct Vector<const N: usize>([f32; N]);

const VERTICES: [Vertex; 8] = [
    Vertex {
        position: Vector([-0.5, -0.5, 0.0]),
        color: Vector([1.0, 0.0, 0.0]),
        texture_coordinates: Vector([0.0, 1.0]),
    },
    Vertex {
        position: Vector([0.5, -0.5, 0.0]),
        color: Vector([0.0, 1.0, 0.0]),
        texture_coordinates: Vector([1.0, 1.0]),
    },
    Vertex {
        position: Vector([0.5, 0.5, 0.0]),
        color: Vector([0.0, 0.0, 1.0]),
        texture_coordinates: Vector([1.0, 0.0]),
    },
    Vertex {
        position: Vector([-0.5, 0.5, 0.0]),
        color: Vector([1.0, 1.0, 1.0]),
        texture_coordinates: Vector([0.0, 0.0]),
    },

    Vertex {
        position: Vector([0.0, 0.0, -1.0]),
        color: Vector([1.0, 0.0, 0.0]),
        texture_coordinates: Vector([0.0, 1.0]),
    },
    Vertex {
        position: Vector([1.0, 0.0, -1.0]),
        color: Vector([0.0, 1.0, 0.0]),
        texture_coordinates: Vector([1.0, 1.0]),
    },
    Vertex {
        position: Vector([1.0, 1.0, -1.0]),
        color: Vector([0.0, 0.0, 1.0]),
        texture_coordinates: Vector([1.0, 0.0]),
    },
    Vertex {
        position: Vector([0.0, 1.0, -1.0]),
        color: Vector([1.0, 1.0, 1.0]),
        texture_coordinates: Vector([0.0, 0.0]),
    },
];

// this item type and size cannot be trivially changed
const VERTEX_INDICES: [u16; 12] = [2, 1, 0, 0, 3, 2,
                                  6, 5, 4, 4, 7, 6
];

struct Vertex {
    position: Vector<3>,
    color: Vector<3>,
    texture_coordinates: Vector<2>,
}

impl Vertex {
    fn get_binding_description() -> vk::VertexInputBindingDescription {
        vk::VertexInputBindingDescription {
            binding: 0,
            stride: std::mem::size_of::<Self>().try_into().unwrap(),
            input_rate: vk::VertexInputRate::VERTEX,
        }
    }

    fn get_attribute_descriptions() -> [vk::VertexInputAttributeDescription; 3] {
        [
            vk::VertexInputAttributeDescription {
                binding: 0,
                location: 0,
                format: vk::Format::R32G32B32_SFLOAT,
                offset: offset_of!(Self, position).try_into().unwrap(),
            },
            vk::VertexInputAttributeDescription {
                binding: 0,
                location: 1,
                format: vk::Format::R32G32B32_SFLOAT,
                offset: offset_of!(Self, color).try_into().unwrap(),
            },
            vk::VertexInputAttributeDescription {
                binding: 0,
                location: 2,
                format: vk::Format::R32G32_SFLOAT,
                offset: offset_of!(Self, texture_coordinates).try_into().unwrap(),
            },
        ]
    }
}

struct VertexBuffer {
    buffer: Buffer,
}

impl VertexBuffer {
    fn new(
        instance: &ash::Instance,
        device: &ash::Device,
        physical_device: vk::PhysicalDevice,
        command_pool: vk::CommandPool,
        queue: vk::Queue,
    ) -> Self {
        unsafe {
            let buffer_size = std::mem::size_of_val(&VERTICES).try_into().unwrap();

            let mut staging_buffer = Buffer::new(
                instance,
                device,
                physical_device,
                buffer_size,
                vk::BufferUsageFlags::TRANSFER_SRC,
                vk::MemoryPropertyFlags::HOST_VISIBLE
                    // could be faster see "Vertex buffer creation section TODO
                    | vk::MemoryPropertyFlags::HOST_COHERENT,
            );

            let map_ptr = device
                .map_memory(
                    staging_buffer.memory,
                    0,
                    buffer_size,
                    vk::MemoryMapFlags::empty(),
                )
                .unwrap();
            let map_ptr = std::mem::transmute::<_, *mut [Vertex; 8]>(map_ptr);
            map_ptr.write(VERTICES);
            device.unmap_memory(staging_buffer.memory);

            let mut vertex_buffer = Buffer::new(
                instance,
                device,
                physical_device,
                buffer_size,
                vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::VERTEX_BUFFER,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            );

            Buffer::copy(
                &mut staging_buffer,
                &mut vertex_buffer,
                buffer_size,
                device,
                command_pool,
                queue,
            );

            staging_buffer.destroy(device);

            Self {
                buffer: vertex_buffer,
            }
        }
    }

    unsafe fn destroy(&mut self, device: &ash::Device) {
        self.buffer.destroy(device);
    }
}

struct IndexBuffer {
    buffer: Buffer,
}

// TODO refactor, dedup with VertexBuffer::new
impl IndexBuffer {
    fn new(
        instance: &ash::Instance,
        device: &ash::Device,
        physical_device: vk::PhysicalDevice,
        command_pool: vk::CommandPool,
        queue: vk::Queue,
    ) -> Self {
        unsafe {
            let buffer_size = std::mem::size_of_val(&VERTEX_INDICES).try_into().unwrap();

            let mut staging_buffer = Buffer::new(
                instance,
                device,
                physical_device,
                buffer_size,
                vk::BufferUsageFlags::TRANSFER_SRC,
                vk::MemoryPropertyFlags::HOST_VISIBLE
                    // could be faster see "Vertex buffer creation section TODO
                    | vk::MemoryPropertyFlags::HOST_COHERENT,
            );

            let map_ptr = device
                .map_memory(
                    staging_buffer.memory,
                    0,
                    buffer_size,
                    vk::MemoryMapFlags::empty(),
                )
                .unwrap();
            let map_ptr = std::mem::transmute::<_, *mut [u16; 12]>(map_ptr);
            map_ptr.write(VERTEX_INDICES);
            device.unmap_memory(staging_buffer.memory);

            let mut index_buffer = Buffer::new(
                instance,
                device,
                physical_device,
                buffer_size,
                vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::INDEX_BUFFER,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            );

            Buffer::copy(
                &mut staging_buffer,
                &mut index_buffer,
                buffer_size,
                device,
                command_pool,
                queue,
            );

            staging_buffer.destroy(device);

            Self {
                buffer: index_buffer,
            }
        }
    }

    // TODO dedup as well
    unsafe fn destroy(&mut self, device: &ash::Device) {
        self.buffer.destroy(device);
    }
}

struct UniformBuffer {
    buffer: Buffer,
    ptr: *mut UniformBufferObject,
}

impl UniformBuffer {
    fn new(
        instance: &ash::Instance,
        device: &ash::Device,
        physical_device: vk::PhysicalDevice,
    ) -> Self {
        unsafe {
            let buffer_size: vk::DeviceSize = std::mem::size_of::<UniformBufferObject>()
                .try_into()
                .unwrap();
            let buffer = Buffer::new(
                instance,
                device,
                physical_device,
                buffer_size,
                vk::BufferUsageFlags::UNIFORM_BUFFER,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            );

            let ptr: *mut std::ffi::c_void = device
                .map_memory(buffer.memory, 0, buffer_size, vk::MemoryMapFlags::empty())
                .unwrap();
            let ptr: *mut UniformBufferObject = std::mem::transmute(ptr);

            Self { buffer, ptr }
        }
    }

    unsafe fn destroy(&mut self, device: &ash::Device) {
        self.buffer.destroy(device);
    }
}

struct Buffer {
    handle: vk::Buffer,
    memory: vk::DeviceMemory,
}

impl Buffer {
    fn new(
        instance: &ash::Instance,
        device: &ash::Device,
        physical_device: vk::PhysicalDevice,
        size: vk::DeviceSize,
        usage: vk::BufferUsageFlags,
        properties: vk::MemoryPropertyFlags,
    ) -> Self {
        unsafe {
            let buffer_create_info = vk::BufferCreateInfo {
                size,
                usage,
                sharing_mode: vk::SharingMode::EXCLUSIVE,
                ..Default::default()
            };

            let handle = device.create_buffer(&buffer_create_info, None).unwrap();

            let memory_requirements = device.get_buffer_memory_requirements(handle);

            let memory_allocate_info = vk::MemoryAllocateInfo {
                allocation_size: memory_requirements.size,
                memory_type_index: Buffer::get_memory_type_index(
                    instance,
                    physical_device,
                    memory_requirements.memory_type_bits,
                    properties,
                ),
                ..Default::default()
            };
            // TODO consider using vulkan memory allocator https://github.com/GPUOpen-LibrariesAndSDKs/VulkanMemoryAllocator
            let memory = device.allocate_memory(&memory_allocate_info, None).unwrap();

            device.bind_buffer_memory(handle, memory, 0).unwrap();

            Self { handle, memory }
        }
    }

    unsafe fn destroy(&mut self, device: &ash::Device) {
        device.destroy_buffer(self.handle, None);
        device.free_memory(self.memory, None);
    }

    fn get_memory_type_index(
        instance: &ash::Instance,
        physical_device: vk::PhysicalDevice,
        memory_type_bits: u32,
        properties: vk::MemoryPropertyFlags,
    ) -> u32 {
        unsafe {
            let physical_device_memory_properties =
                instance.get_physical_device_memory_properties(physical_device);
            for index in 0..physical_device_memory_properties.memory_type_count {
                if memory_type_bits & (1 << index) != 0
                    && physical_device_memory_properties.memory_types
                        [usize::try_from(index).unwrap()]
                    .property_flags
                        & properties
                        == properties
                {
                    return index;
                }
            }
            panic!();
        }
    }

    fn copy(
        source: &mut Buffer,
        destination: &mut Buffer,
        size: vk::DeviceSize,
        device: &ash::Device,
        command_pool: vk::CommandPool,
        queue: vk::Queue,
    ) {
        unsafe {
            // TODO do this with a command pool with VK_COMMAND_POOL_CREATE_TRNSIENT_BIT
            let command_buffer = BegunOneTimeCommandBuffer::new(device, command_pool);

            let copy_region = vk::BufferCopy {
                size,
                ..Default::default()
            };

            device.cmd_copy_buffer(
                command_buffer.handle,
                source.handle,
                destination.handle,
                &[copy_region],
            );

            command_buffer.submit(device, queue, command_pool);
        }
    }
}

fn bytes_to_u32_slice(bytes: &[u8]) -> Result<&[u32], ()> {
    unsafe {
        if bytes.as_ptr() as usize % std::mem::align_of::<u32>() == 0
            && bytes.len() % std::mem::size_of::<u32>() == 0
        {
            Ok(std::slice::from_raw_parts(
                bytes.as_ptr().cast(),
                bytes.len() / std::mem::size_of::<u32>(),
            ))
        } else {
            Err(())
        }
    }
}

fn create_instance(
    entry: &ash::Entry,
    enabled_extension_names: &[*const i8],
) -> Result<ash::Instance, vk::Result> {
    let app_info = vk::ApplicationInfo {
        p_application_name: APP_NAME.as_ptr(),
        application_version: 0,
        //  api_version: vk::make_api_version(0, 1, 0, 0),
        ..Default::default()
    };

    let validation_layers = [cstr!("VK_LAYER_KHRONOS_validation").as_ptr()];

    let enabled_layers: &[*const c_char] = if cfg!(debug_assertions) {
        &validation_layers
    } else {
        &[]
    };

    // at the end of the day, some things can only be done at runtime
    let instance_info = vk::InstanceCreateInfo {
        p_application_info: &app_info,
        pp_enabled_extension_names: enabled_extension_names.as_ptr(),
        enabled_extension_count: enabled_extension_names.len().try_into().unwrap(),
        pp_enabled_layer_names: enabled_layers.as_ptr(),
        enabled_layer_count: enabled_layers.len().try_into().unwrap(),
        ..Default::default()
    };
    unsafe { entry.create_instance(&instance_info, None) }
}

fn device_is_suitable(_device: &vk::PhysicalDevice) -> bool {
    // TODO complete
    // also do supported needed vk::PhysicalDeviceFeatures, such as samplerAnisotropy
    true
}

fn pick_physical_device(instance: &ash::Instance) -> Option<vk::PhysicalDevice> {
    unsafe {
        for device in instance.enumerate_physical_devices().unwrap() {
            let properties = instance.get_physical_device_properties(device);
            println!(
                "device name: {}",
                std::str::from_utf8(&std::mem::transmute::<_, [u8; 256]>(properties.device_name))
                    .unwrap()
            );

            if device_is_suitable(&device) {
                return Some(device);
            }
        }
        None
    }
}

fn find_queue_family_index(instance: &ash::Instance, device: &vk::PhysicalDevice) -> Option<u32> {
    unsafe {
        for (index, queue_family_properties) in instance
            .get_physical_device_queue_family_properties(*device)
            .into_iter()
            .enumerate()
        {
            if queue_family_properties
                .queue_flags
                .contains(vk::QueueFlags::GRAPHICS)
            {
                return Some(index.try_into().unwrap_unchecked());
            }
        }
        None
    }
}

fn create_logical_device(
    instance: &ash::Instance,
    device: &vk::PhysicalDevice,
    queue_family_index: u32,
) -> Result<ash::Device, vk::Result> {
    let priorities = [1.0];
    let queue_create_info = vk::DeviceQueueCreateInfo {
        queue_family_index,
        // queue_family_index,
        queue_count: 1,
        p_queue_priorities: priorities.as_ptr(),
        ..Default::default()
    };

    let enabled_features = vk::PhysicalDeviceFeatures {
        sampler_anisotropy: vk::TRUE,
        ..Default::default()
    };

    // let queue_create_info = queue_info;
    let device_create_info = vk::DeviceCreateInfo {
        p_queue_create_infos: &queue_create_info,
        queue_create_info_count: 1,
        pp_enabled_extension_names: &khr::Swapchain::name().as_ptr(),
        enabled_extension_count: 1,
        p_enabled_features: &enabled_features,
        ..Default::default()
    };
    unsafe { instance.create_device(*device, &device_create_info, None) }
}

fn create_swapchain(
    swapchain_loader: &khr::Swapchain,
    surface: vk::SurfaceKHR,
    extent: vk::Extent2D,
    surface_capabilities: vk::SurfaceCapabilitiesKHR,
    surface_format: vk::SurfaceFormatKHR,
) -> vk::SwapchainKHR {
    let mut min_image_count = surface_capabilities.min_image_count + 1;
    if min_image_count > surface_capabilities.max_image_count {
        min_image_count = surface_capabilities.min_image_count;
    }
    assert!(
        surface_capabilities.max_image_count == 0
            || min_image_count <= surface_capabilities.max_image_count
    );

    let create_info = vk::SwapchainCreateInfoKHR {
        min_image_count,
        image_array_layers: 1,
        image_extent: extent,
        image_format: surface_format.format,
        image_color_space: surface_format.color_space,
        image_usage: vk::ImageUsageFlags::COLOR_ATTACHMENT,
        image_sharing_mode: vk::SharingMode::EXCLUSIVE,
        present_mode: vk::PresentModeKHR::IMMEDIATE,
        composite_alpha: vk::CompositeAlphaFlagsKHR::OPAQUE,
        pre_transform: vk::SurfaceTransformFlagsKHR::IDENTITY,
        clipped: vk::TRUE,
        surface,
        ..Default::default()
    };

    unsafe {
        swapchain_loader
            .create_swapchain(&create_info, None)
            .unwrap()
    }
}

fn get_surface_capabilities(
    surface_loader: &khr::Surface,
    physical_device: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
) -> vk::SurfaceCapabilitiesKHR {
    unsafe {
        surface_loader
            .get_physical_device_surface_capabilities(physical_device, surface)
            .unwrap()
    }
}

fn get_extent(surface_capabilities: vk::SurfaceCapabilitiesKHR, window: &Window) -> vk::Extent2D {
    let size = window.inner_size();
    match surface_capabilities.current_extent.width {
        std::u32::MAX => vk::Extent2D {
            width: size.width,
            height: size.height,
        },
        _ => surface_capabilities.current_extent,
    }
}

fn get_surface_format(
    surface_loader: &khr::Surface,
    physical_device: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
) -> Option<vk::SurfaceFormatKHR> {
    unsafe {
        surface_loader
            .get_physical_device_surface_formats(physical_device, surface)
            .unwrap()
            .into_iter()
            .find(|x| x.format == vk::Format::B8G8R8A8_SRGB)
    }
}

fn create_image_views(
    device: &ash::Device,
    swapchain_images: Vec<vk::Image>,
    image_format: vk::Format,
) -> Vec<vk::ImageView> {
    let mut image_views = Vec::with_capacity(swapchain_images.len());
    for image in swapchain_images {
        image_views.push(create_image_view(device, image, image_format, vk::ImageAspectFlags::COLOR));
    }
    image_views
}

fn create_shader_module(device: &ash::Device, bytecode: &[u32]) -> vk::ShaderModule {
    let create_info = vk::ShaderModuleCreateInfo {
        p_code: bytecode.as_ptr(),
        code_size: std::mem::size_of_val(bytecode),
        ..Default::default()
    };

    unsafe { device.create_shader_module(&create_info, None).unwrap() }
}

fn create_pipeline_layout(
    device: &ash::Device,
    descriptor_set_layouts: &[vk::DescriptorSetLayout],
) -> vk::PipelineLayout {
    unsafe {
        let create_info = vk::PipelineLayoutCreateInfo {
            set_layout_count: descriptor_set_layouts.len().try_into().unwrap(),
            p_set_layouts: descriptor_set_layouts.as_ptr(),
            ..Default::default()
        };
        device.create_pipeline_layout(&create_info, None).unwrap()
    }
}

fn create_render_pass(device: &ash::Device, color_format: vk::Format, depth_format: vk::Format) -> vk::RenderPass {
    let color_attachment = vk::AttachmentDescription {
        format: color_format,
        samples: vk::SampleCountFlags::TYPE_1,
        load_op: vk::AttachmentLoadOp::CLEAR,
        store_op: vk::AttachmentStoreOp::STORE,
        stencil_load_op: vk::AttachmentLoadOp::DONT_CARE,
        stencil_store_op: vk::AttachmentStoreOp::DONT_CARE,
        initial_layout: vk::ImageLayout::UNDEFINED,
        final_layout: vk::ImageLayout::PRESENT_SRC_KHR,
        ..Default::default()
    };

    let color_attachment_ref = vk::AttachmentReference {
        attachment: 0,
        layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
    };

    let depth_attachment = vk::AttachmentDescription {
        // TODO don't compute twice?
        format: depth_format,
        samples: vk::SampleCountFlags::TYPE_1,
        load_op: vk::AttachmentLoadOp::CLEAR,
        store_op: vk::AttachmentStoreOp::DONT_CARE,
        stencil_load_op: vk::AttachmentLoadOp::DONT_CARE,
        stencil_store_op: vk::AttachmentStoreOp::DONT_CARE,
        initial_layout: vk::ImageLayout::UNDEFINED,
        final_layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
        ..Default::default()
    };

    let depth_attachment_ref = vk::AttachmentReference {
        attachment: 1,
        layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
    };

    let subpass = vk::SubpassDescription {
        pipeline_bind_point: vk::PipelineBindPoint::GRAPHICS,
        color_attachment_count: 1,
        p_color_attachments: &color_attachment_ref,
        p_depth_stencil_attachment: &depth_attachment_ref,
        ..Default::default()
    };

    let dependency = vk::SubpassDependency {
        src_subpass: vk::SUBPASS_EXTERNAL,
        dst_subpass: 0,
        src_stage_mask: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS,
        src_access_mask: vk::AccessFlags::empty(),
        dst_stage_mask: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS,
        dst_access_mask: vk::AccessFlags::COLOR_ATTACHMENT_WRITE | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
        dependency_flags: vk::DependencyFlags::empty(),
    };

    let attachments = [color_attachment, depth_attachment];

    let create_info = vk::RenderPassCreateInfo {
        // TODO remove tight coupling with number of attachments in framebuffer and in render pass
        attachment_count: attachments.len().try_into().unwrap(),
        p_attachments: attachments.as_ptr(),
        subpass_count: 1,
        p_subpasses: &subpass,
        p_dependencies: &dependency,
        dependency_count: 1,
        ..Default::default()
    };

    unsafe { device.create_render_pass(&create_info, None).unwrap() }
}

fn create_framebuffers(
    device: &ash::Device,
    swapchain_image_views: &Vec<vk::ImageView>,
    depth_image_view: vk::ImageView,
    render_pass: vk::RenderPass,
    extent: vk::Extent2D,
) -> Vec<vk::Framebuffer> {
    let mut framebuffers = Vec::with_capacity(swapchain_image_views.len());
    for swapchain_image_view in swapchain_image_views {
        let attachments = [*swapchain_image_view, depth_image_view];

        let create_info = vk::FramebufferCreateInfo {
            render_pass,
            attachment_count: attachments.len().try_into().unwrap(),
            p_attachments: attachments.as_ptr(),
            width: extent.width,
            height: extent.height,
            layers: 1,
            ..Default::default()
        };

        framebuffers.push(unsafe { device.create_framebuffer(&create_info, None).unwrap() });
    }
    framebuffers
}

fn create_command_pool(device: &ash::Device, queue_family_index: u32) -> vk::CommandPool {
    let create_info = vk::CommandPoolCreateInfo {
        flags: vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER,
        queue_family_index,
        ..Default::default()
    };

    unsafe { device.create_command_pool(&create_info, None).unwrap() }
}

fn create_command_buffers(
    device: &ash::Device,
    command_pool: vk::CommandPool,
    count: u32,
) -> Vec<vk::CommandBuffer> {
    unsafe {
        let create_info = vk::CommandBufferAllocateInfo {
            command_pool,
            level: vk::CommandBufferLevel::PRIMARY,
            command_buffer_count: count,
            ..Default::default()
        };

        device.allocate_command_buffers(&create_info).unwrap()
    }
}

fn create_semaphore(device: &ash::Device) -> vk::Semaphore {
    unsafe {
        let create_info = vk::SemaphoreCreateInfo::default();

        device.create_semaphore(&create_info, None).unwrap()
    }
}

fn create_fence(device: &ash::Device, signaled: bool) -> vk::Fence {
    unsafe {
        let create_info = vk::FenceCreateInfo {
            flags: if signaled {
                vk::FenceCreateFlags::SIGNALED
            } else {
                vk::FenceCreateFlags::default()
            },
            ..Default::default()
        };

        device.create_fence(&create_info, None).unwrap()
    }
}

// vulkan shader alignment requirement
#[repr(C, align(16))]
struct AlignedMat4(Mat4);

// if this implemented drop drop may not be called because of the way
// write_ubo is implemented
#[allow(dead_code)]
pub struct UniformBufferObject {
    model: AlignedMat4,
    view: AlignedMat4,
    projection: AlignedMat4,
}

// this only works for the existing UBO object, could modify/abstract
fn create_descriptor_set_layout(device: &ash::Device) -> vk::DescriptorSetLayout {
    unsafe {
        let ubo_layout_binding = vk::DescriptorSetLayoutBinding {
            binding: 0,
            descriptor_type: vk::DescriptorType::UNIFORM_BUFFER,
            descriptor_count: 1,
            stage_flags: vk::ShaderStageFlags::VERTEX,
            ..Default::default()
        };

        let sampler_layout_binding = vk::DescriptorSetLayoutBinding {
            binding: 1,
            descriptor_type: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            descriptor_count: 1,
            stage_flags: vk::ShaderStageFlags::FRAGMENT,
            ..Default::default()
        };

        let bindings = [ubo_layout_binding, sampler_layout_binding];

        let create_info = vk::DescriptorSetLayoutCreateInfo {
            binding_count: bindings.len().try_into().unwrap(),
            p_bindings: bindings.as_ptr(),
            ..Default::default()
        };
        device
            .create_descriptor_set_layout(&create_info, None)
            .unwrap()
    }
}

fn create_descriptor_pool(device: &ash::Device, max_sets: u32) -> vk::DescriptorPool {
    unsafe {
        let pool_sizes = [vk::DescriptorPoolSize {
            ty: vk::DescriptorType::UNIFORM_BUFFER,
            // this requires that descriptor sets use at most 1 uniform buffer descriptor
            descriptor_count: max_sets,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            descriptor_count: max_sets,
        }];

        // TODO consider enabling best practice validation
        let create_info = vk::DescriptorPoolCreateInfo {
            pool_size_count: pool_sizes.len().try_into().unwrap(),
            p_pool_sizes: pool_sizes.as_ptr(),
            max_sets,
            ..Default::default()
        };
        device.create_descriptor_pool(&create_info, None).unwrap()
    }
}

fn create_descriptor_sets(
    device: &ash::Device,
    descriptor_pool: vk::DescriptorPool,
    layout: vk::DescriptorSetLayout,
    count: u32,
) -> Vec<vk::DescriptorSet> {
    unsafe {
        let layouts = vec![layout; count.try_into().unwrap()];
        let allocate_info = vk::DescriptorSetAllocateInfo {
            descriptor_pool,
            descriptor_set_count: count,
            p_set_layouts: layouts.as_ptr(),
            ..Default::default()
        };
        device.allocate_descriptor_sets(&allocate_info).unwrap()
    }
}

fn configure_descriptor_sets(
    device: &ash::Device,
    descriptor_sets: &[vk::DescriptorSet],
    uniform_buffers: &[UniformBuffer],
    image_view: vk::ImageView,
    sampler: vk::Sampler,
) {
    debug_assert!(descriptor_sets.len() == uniform_buffers.len());
    let len = descriptor_sets.len();

    unsafe {
        let mut buffer_infos: Vec<vk::DescriptorBufferInfo> = Vec::with_capacity(len);
        let mut image_infos: Vec<vk::DescriptorImageInfo> = Vec::with_capacity(len);
        let mut write_descriptor_sets: Vec<vk::WriteDescriptorSet> = Vec::with_capacity(len);

        for i in 0..len {
            buffer_infos.push(vk::DescriptorBufferInfo {
                buffer: uniform_buffers[i].buffer.handle,
                offset: 0,
                range: vk::WHOLE_SIZE,
            });
            image_infos.push(vk::DescriptorImageInfo {
                image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                image_view,
                sampler,
            });
            write_descriptor_sets.push(vk::WriteDescriptorSet {
                dst_set: descriptor_sets[i],
                dst_binding: 0,
                dst_array_element: 0,
                descriptor_type: vk::DescriptorType::UNIFORM_BUFFER,
                descriptor_count: 1,
                p_buffer_info: &buffer_infos[i],
                ..Default::default()
            });
            write_descriptor_sets.push(vk::WriteDescriptorSet {
                dst_set: descriptor_sets[i],
                dst_binding: 1,
                dst_array_element: 0,
                descriptor_type: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                descriptor_count: 1,
                p_image_info: &image_infos[i],
                ..Default::default()
            });
        }

        device.update_descriptor_sets(&write_descriptor_sets, &[]);
    }
}

fn create_texture_image(instance: &ash::Instance, device: &ash::Device, queue: vk::Queue, command_pool: vk::CommandPool, physical_device: vk::PhysicalDevice) -> Image {
    unsafe {
        let image = ImageReader::open("textures/texture.jpg").unwrap().decode().unwrap().into_rgba8();
        // TODO make this image.len()? which is correct?
        let buffer_size = std::mem::size_of_val(&*image);

        let mut staging_buffer = Buffer::new(instance, device, physical_device, buffer_size.try_into().unwrap(), vk::BufferUsageFlags::TRANSFER_SRC, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT);

        // TODO make writing a method on Buffer, refactor other things like this
        let map_ptr = device
            .map_memory(
                staging_buffer.memory,
                0,
                buffer_size.try_into().unwrap(),
                vk::MemoryMapFlags::empty(),
            )
            .unwrap();
        let map_ptr = std::mem::transmute::<_, *mut u8>(map_ptr);
        map_ptr.copy_from_nonoverlapping(image.as_ptr(), image.len());
        device.unmap_memory(staging_buffer.memory);
        // tutorial does this
        // drop(image);

        // TODO make format vary by property of image
        // TODO make selected supported format
        let mut texture_image = Image::new(instance, device, physical_device, image.width(), image.height(), vk::Format::R8G8B8A8_SRGB, vk::ImageTiling::OPTIMAL, vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED,
                     vk::MemoryPropertyFlags::DEVICE_LOCAL);
        
        transition_image_layout(device, queue, command_pool, &texture_image, vk::Format::R8G8B8A8_SRGB, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);

        texture_image.copy_buffer(device, queue, command_pool, staging_buffer.handle, image.width(), image.height());

        transition_image_layout(device, queue, command_pool, &texture_image, vk::Format::R8G8B8A8_SRGB, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);

        staging_buffer.destroy(device);

        return texture_image
    }
}

// TODO encode layout in type system
struct Image {
    handle: vk::Image,
    memory: vk::DeviceMemory
}

impl Image {
    fn new(instance: &ash::Instance, device: &ash::Device, physical_device: vk::PhysicalDevice, width: u32, height: u32, format: vk::Format, tiling: vk::ImageTiling, usage: vk::ImageUsageFlags, properties: vk::MemoryPropertyFlags) -> Self {
        unsafe {
            // TODO make use the best format that is supported rather than just failing
            let image_create_info = vk::ImageCreateInfo {
                image_type: vk::ImageType::TYPE_2D,
                extent: vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                },
                mip_levels: 1,
                array_layers: 1,
                format,
                tiling,
                initial_layout: vk::ImageLayout::UNDEFINED,
                usage,
                sharing_mode: vk::SharingMode::EXCLUSIVE,
                samples: vk::SampleCountFlags::TYPE_1,
                flags: vk::ImageCreateFlags::empty(),
                ..Default::default()
            };

            let image = device.create_image(&image_create_info, None).unwrap();

            let memory_requirements = device.get_image_memory_requirements(image);

            let memory_allocate_info = vk::MemoryAllocateInfo {
                allocation_size: memory_requirements.size,
                memory_type_index: Buffer::get_memory_type_index(instance, physical_device, memory_requirements.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL),
                ..Default::default()
            };

            let memory = device.allocate_memory(&memory_allocate_info, None).unwrap();

            device.bind_image_memory(image, memory, 0).unwrap();

            Self {
                handle: image,
                memory,
            }
        }
    }

    fn copy_buffer(&mut self, device: &ash::Device, queue: vk::Queue, command_pool: vk::CommandPool, buffer: vk::Buffer, width: u32, height: u32) {
        unsafe {
            let command_buffer = BegunOneTimeCommandBuffer::new(device, command_pool);

            let region = vk::BufferImageCopy {
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image_subresource: vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                },
                image_offset: vk::Offset3D {
                    x: 0,
                    y: 0,
                    z: 0,
                },
                image_extent: vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                },
            };

            device.cmd_copy_buffer_to_image(command_buffer.handle, buffer, self.handle, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &[region]);

            command_buffer.submit(device, queue, command_pool);
        }
    }

    fn destroy(&mut self, device: &ash::Device) {
        unsafe {
            device.destroy_image(self.handle, None);
            device.free_memory(self.memory, None);
        }
    }
}

// TODO add compile time check that this is submitted
struct BegunOneTimeCommandBuffer {
    handle: vk::CommandBuffer,
}

impl BegunOneTimeCommandBuffer {
    fn new(device: &ash::Device, command_pool: vk::CommandPool) -> Self {
        // TODO think about safety here
        unsafe {
            // TODO do this with a command pool with VK_COMMAND_POOL_CREATE_TRNSIENT_BIT
            let allocate_info = vk::CommandBufferAllocateInfo {
                level: vk::CommandBufferLevel::PRIMARY,
                command_pool,
                command_buffer_count: 1,
                ..Default::default()
            };

            let command_buffer = device.allocate_command_buffers(&allocate_info).unwrap()[0];

            let begin_info = vk::CommandBufferBeginInfo {
                flags: vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT,
                ..Default::default()
            };

            device.begin_command_buffer(command_buffer, &begin_info).unwrap();

            Self {
                handle: command_buffer,
            }
        }
    }

    fn submit(self, device: &ash::Device, queue: vk::Queue, command_pool: vk::CommandPool) {
        // TODO think about safety here
        unsafe {
            device.end_command_buffer(self.handle).unwrap();

            let submit_info = vk::SubmitInfo {
                command_buffer_count: 1,
                p_command_buffers: &self.handle,
                ..Default::default()
            };

            device
                .queue_submit(queue, &[submit_info], vk::Fence::null())
                .unwrap();
            // TODO make this less coarse, use fence
            device.queue_wait_idle(queue).unwrap();

            device.free_command_buffers(command_pool, &[self.handle]);

        }
    }
}

fn transition_image_layout(device: &ash::Device, queue: vk::Queue, command_pool: vk::CommandPool, image: &Image, format: vk::Format, old_layout: vk::ImageLayout , new_layout: vk::ImageLayout) {
    unsafe {
        let command_buffer = BegunOneTimeCommandBuffer::new(device, command_pool);

        // TODO make this behavior determined (and checked) at compile time
        let transition_rules = LayoutTransitionRules::for_transition(old_layout, new_layout);

        let barrier = vk::ImageMemoryBarrier {
            old_layout,
            new_layout,
            src_queue_family_index: vk::QUEUE_FAMILY_IGNORED,
            dst_queue_family_index: vk::QUEUE_FAMILY_IGNORED,
            image: image.handle,
            subresource_range: vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            },
            src_access_mask: transition_rules.src_access_mask,
            dst_access_mask: transition_rules.dst_access_mask,
            ..Default::default()
        };
        device.cmd_pipeline_barrier(command_buffer.handle, transition_rules.src_stage_mask, transition_rules.dst_stage_mask, vk::DependencyFlags::empty(), &[], &[], &[barrier]);

        command_buffer.submit(device, queue, command_pool);
    }
}

struct LayoutTransitionRules {
    src_access_mask: vk::AccessFlags,
    dst_access_mask: vk::AccessFlags,
    src_stage_mask: vk::PipelineStageFlags,
    dst_stage_mask: vk::PipelineStageFlags,
}

impl LayoutTransitionRules {
    fn for_transition(old_layout: vk::ImageLayout, new_layout: vk::ImageLayout) -> Self {
        if old_layout == vk::ImageLayout::UNDEFINED && new_layout == vk::ImageLayout::TRANSFER_DST_OPTIMAL {
            Self {
                src_access_mask: vk::AccessFlags::empty(),
                dst_access_mask: vk::AccessFlags::TRANSFER_WRITE,
                src_stage_mask: vk::PipelineStageFlags::TOP_OF_PIPE,
                dst_stage_mask: vk::PipelineStageFlags::TRANSFER,
            }
        } else if old_layout == vk::ImageLayout::TRANSFER_DST_OPTIMAL && new_layout == vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL {
            Self {
                src_access_mask: vk::AccessFlags::TRANSFER_WRITE,
                dst_access_mask: vk::AccessFlags::SHADER_READ,
                src_stage_mask: vk::PipelineStageFlags::TRANSFER,
                dst_stage_mask: vk::PipelineStageFlags::FRAGMENT_SHADER,
            }
        } else {
            panic!();
        }
    }
}

fn create_texture_image_view(device: &ash::Device, image: vk::Image) -> vk::ImageView {
    create_image_view(device, image, vk::Format::R8G8B8A8_SRGB, vk::ImageAspectFlags::COLOR)
}

fn create_image_view(device: &ash::Device, image: vk::Image, format: vk::Format, aspect_flags: vk::ImageAspectFlags) -> vk::ImageView {
    unsafe {
        let create_info = vk::ImageViewCreateInfo {
            image,
            view_type: vk::ImageViewType::TYPE_2D,
            format,
            subresource_range: vk::ImageSubresourceRange {
                aspect_mask: aspect_flags,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            },
            components: vk::ComponentMapping {
                r: vk::ComponentSwizzle::IDENTITY,
                g: vk::ComponentSwizzle::IDENTITY,
                b: vk::ComponentSwizzle::IDENTITY,
                a: vk::ComponentSwizzle::IDENTITY,
            },
            ..Default::default()
        };
     
        device.create_image_view(&create_info, None).unwrap()
    }
}

fn create_texture_sampler(instance: &ash::Instance, physical_device: vk::PhysicalDevice, device: &ash::Device) -> vk::Sampler {
    unsafe {
        // TODO make this a member of renderer
        let physical_device_properties = instance.get_physical_device_properties(physical_device);

        let create_info = vk::SamplerCreateInfo {
            mag_filter: vk::Filter::LINEAR,
            min_filter: vk::Filter::LINEAR,
            address_mode_u: vk::SamplerAddressMode::REPEAT,
            address_mode_v: vk::SamplerAddressMode::REPEAT,
            address_mode_w: vk::SamplerAddressMode::REPEAT,
            anisotropy_enable: vk::TRUE,
            max_anisotropy: physical_device_properties.limits.max_sampler_anisotropy,
            border_color: vk::BorderColor::INT_OPAQUE_BLACK,
            unnormalized_coordinates: vk::FALSE,
            compare_enable: vk::FALSE,
            compare_op: vk::CompareOp::ALWAYS,
            mipmap_mode: vk::SamplerMipmapMode::LINEAR,
            mip_lod_bias: 0.0,
            min_lod: 0.0,
            max_lod: 0.0,
            ..Default::default()
        };

        device.create_sampler(&create_info, None).unwrap()
    }
}

fn get_depth_format(instance: &ash::Instance, physical_device: vk::PhysicalDevice) -> vk::Format {
    let candidates = [vk::Format::D32_SFLOAT, vk::Format::D32_SFLOAT_S8_UINT, vk::Format::D24_UNORM_S8_UINT];
    get_supported_format(instance, physical_device, candidates, vk::ImageTiling::OPTIMAL, vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT)
}

fn get_supported_format(instance: &ash::Instance, physical_device: vk::PhysicalDevice, candidates: impl IntoIterator<Item=vk::Format>, tiling: vk::ImageTiling , features: vk::FormatFeatureFlags ) -> vk::Format {
    for format in candidates {
        let format_properties = unsafe { instance.get_physical_device_format_properties(physical_device, format) };
        if tiling == vk::ImageTiling::LINEAR && (format_properties.linear_tiling_features & features) == features {
            return format;
        } else if tiling == vk::ImageTiling::OPTIMAL && (format_properties.optimal_tiling_features & features) == features {
            return format;
        }
    }
    panic!();
}

fn has_stencil_component(format: vk::Format) -> bool {
    format == vk::Format::D32_SFLOAT_S8_UINT || format == vk::Format::D24_UNORM_S8_UINT
}

