use vello::wgpu::util::StagingBelt;
use vello::wgpu::{Buffer, BufferDescriptor, BufferSize, BufferUsages, Device};

use super::FrameEncoder;

const CHUNK: u64 = 16 * 1024;
const RETAIN: u64 = 512 * 1024;

// Each input read simultaneously by a pass needs its own destination.
#[derive(Clone, Copy)]
pub(super) enum Input {
    Quads,
    Canvas,
    Settings,
    Size,
    Time,
    Placement,
    Values,
}

#[derive(Default)]
pub(super) struct Uploads {
    buffers: [Option<Buffer>; Input::Values as usize + 1],
    pub(super) belt: Option<StagingBelt>,
    created: usize,
    reused: usize,
    bytes: u64,
}

fn capacity(current: u64, size: u64) -> u64 {
    // Even an empty upload must return a nonempty buffer for binding.
    let size = size.max(size_of::<f32>() as u64);
    if size <= current {
        current
    } else if size <= RETAIN {
        size.next_power_of_two()
    } else {
        size
    }
}

impl FrameEncoder {
    pub(super) fn release_idle_uploads(&mut self) {
        // An unsubmitted encoder still needs its staging belt at submit time.
        if self.encoder.is_none() {
            self.uploads = Uploads::default();
        }
    }

    // The copy sits between the previous pass and the next one, even when both
    // use the same destination in one submission. Queue writes would run first.
    pub(super) fn upload(&mut self, device: &Device, input: Input, data: &[f32]) -> Buffer {
        let size = std::mem::size_of_val(data) as u64;
        let uploads = &mut self.uploads;
        let slot = &mut uploads.buffers[input as usize];
        let capacity = capacity(slot.as_ref().map_or(0, Buffer::size), size);
        let buffer = if let Some(buffer) = slot.as_ref().filter(|b| b.size() == capacity) {
            uploads.reused += 1;
            buffer.clone()
        } else {
            let usage = match input {
                Input::Quads => BufferUsages::STORAGE,
                _ => BufferUsages::UNIFORM,
            };
            #[cfg(test)]
            let usage = usage | BufferUsages::COPY_SRC;
            let buffer = device.create_buffer(&BufferDescriptor {
                label: Some("kanade draw input"),
                size: capacity,
                usage: usage | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            uploads.created += 1;
            if capacity <= RETAIN {
                *slot = Some(buffer.clone());
            }
            buffer
        };
        let Some(copy_size) = BufferSize::new(size) else {
            return buffer;
        };
        uploads.bytes += size;
        let belt = uploads
            .belt
            .get_or_insert_with(|| StagingBelt::new(device.clone(), CHUNK));
        let encoder = self
            .encoder
            .get_or_insert_with(|| device.create_command_encoder(&Default::default()));
        belt.write_buffer(encoder, &buffer, 0, copy_size)
            .slice(..)
            .into_chunks::<4>()
            .0
            .write_iter(data.iter().copied().map(f32::to_ne_bytes));
        buffer
    }
}

impl Uploads {
    pub(super) fn end_frame(&mut self) {
        if crate::timing::enabled() {
            let retained: u64 = self.buffers.iter().flatten().map(Buffer::size).sum();
            eprintln!(
                "gpu uploads created {} reused {} bytes {} destination_bytes {}",
                self.created, self.reused, self.bytes, retained
            );
        }
        // A burst should not leave its staging chunks in the window's pool.
        if self.bytes > RETAIN {
            self.belt = None;
        }
        self.created = 0;
        self.reused = 0;
        self.bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::gpu::{shared, wait::wait};
    use vello::wgpu::{MapMode, PollType};

    #[test]
    fn quad_batches_reuse_capacity_and_avoid_rounding_oversized_uploads() {
        assert_eq!(capacity(0, 0), 4);
        let warm = capacity(0, 144 * 3);
        assert_eq!(capacity(warm, 0), warm);
        assert_eq!(warm, 512);
        assert_eq!(capacity(warm, 144), warm);
        assert_eq!(capacity(warm, 144 * 4), 1024);
        assert_eq!(capacity(warm, RETAIN), RETAIN);
        assert_eq!(capacity(warm, RETAIN + 16), RETAIN + 16);
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn empty_upload_skips_staging_and_submits_a_waitable_frame() {
        let adapter = wait(shared::instance().request_adapter(&Default::default())).unwrap();
        let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
        let mut frame = FrameEncoder::default();
        let buffer = frame.upload(&device, Input::Quads, &[]);
        assert!(buffer.size() > 0);
        assert_eq!(frame.uploads.bytes, 0);
        assert!(frame.uploads.belt.is_none());
        assert!(frame.encoder.is_none());
        let submission = frame.submit(&queue);
        device
            .poll(PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(std::time::Duration::from_secs(10)),
            })
            .unwrap();
    }

    #[test]
    #[ignore = "requires a Vulkan adapter"]
    fn ordered_copies_preserve_draw_inputs_across_flushes_and_frames() {
        let adapter = wait(shared::instance().request_adapter(&Default::default())).unwrap();
        let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
        let readback = device.create_buffer(&BufferDescriptor {
            label: None,
            size: 64,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut frame = FrameEncoder::default();
        for i in 0..4 {
            let buffer = frame.upload(&device, Input::Quads, &[i as f32; 4]);
            frame
                .acquire(&device)
                .copy_buffer_to_buffer(&buffer, 0, &readback, i * 16, 16);
            if i == 0 {
                frame.release_idle_uploads();
                assert!(frame.uploads.belt.is_some());
                assert!(frame.uploads.buffers[Input::Quads as usize].is_some());
            } else if i == 1 {
                frame.flush(&device, &queue);
            } else if i == 2 {
                frame.submit(&queue);
                assert_eq!((frame.uploads.created, frame.uploads.reused), (1, 2));
                frame.uploads.end_frame();
            }
        }
        assert_eq!((frame.uploads.created, frame.uploads.reused), (0, 1));
        frame.submit(&queue);
        frame.uploads.end_frame();
        assert!(frame.uploads.belt.is_some());
        frame.release_idle_uploads();
        assert!(frame.uploads.belt.is_none());
        assert!(frame.uploads.buffers.iter().all(Option::is_none));

        frame.upload(&device, Input::Quads, &[0.0; 4]);
        assert_eq!((frame.uploads.created, frame.uploads.reused), (1, 0));
        let burst = vec![0.0; (RETAIN / 4) as usize + 4];
        frame.upload(&device, Input::Quads, &burst);
        frame.submit(&queue);
        frame.uploads.end_frame();
        assert!(frame.uploads.belt.is_none());
        assert_eq!(
            frame.uploads.buffers[Input::Quads as usize]
                .as_ref()
                .unwrap()
                .size(),
            16
        );
        readback.map_async(MapMode::Read, .., |result| result.unwrap());
        device.poll(PollType::wait_indefinitely()).unwrap();
        let bytes = readback.get_mapped_range(..).unwrap();
        for (i, chunk) in bytes.as_chunks::<16>().0.iter().enumerate() {
            assert_eq!(chunk, [i as f32; 4].map(f32::to_ne_bytes).as_flattened());
        }
    }
}
