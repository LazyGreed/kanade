use std::io::{ErrorKind, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use smithay_client_toolkit::{
    data_device_manager::{WritePipe, data_source::DragSource},
    reexports::calloop::timer::{TimeoutAction, Timer},
    seat::pointer::PointerData,
};
use wayland_client::{
    Proxy,
    protocol::{
        wl_data_device_manager::DndAction, wl_data_source::WlDataSource, wl_surface::WlSurface,
    },
};

use super::{WaylandState, data_device::URI_LIST};
use crate::input::dropped;

pub(super) struct FileDrag {
    source: DragSource,
    list: String,
}

impl WaylandState {
    pub(super) fn start_file_drag(&mut self, origin: &WlSurface, serial: u32, path: &Path) {
        let (Some(manager), Some(device), Some(pointer)) = (
            &self.data_device_manager,
            &self.data_device,
            &self.pointer_device,
        ) else {
            return;
        };
        // Only v3 negotiates COPY and reports completion. A grab belongs to one seat.
        if device.inner().version() < 3
            || pointer
                .pointer()
                .data::<PointerData<()>>()
                .is_none_or(|data| data.seat() != device.data().seat())
        {
            return;
        }
        let Some(list) = dropped::uri_list(path) else {
            return;
        };
        let source = manager.create_drag_and_drop_source(&self.qh, [URI_LIST], DndAction::Copy);
        source.start_drag(device, origin, None, serial);
        self.file_drag = Some(FileDrag { source, list });
    }

    pub(super) fn end_file_drag(&mut self, source: &WlDataSource) {
        if self
            .file_drag
            .as_ref()
            .is_some_and(|drag| drag.source.inner() == source)
        {
            self.file_drag = None;
        }
    }

    pub(super) fn send_file_drag(&self, source: &WlDataSource, mime: &str, mut pipe: WritePipe) {
        if mime != URI_LIST
            || !self
                .file_drag
                .as_ref()
                .is_some_and(|drag| drag.source.inner() == source)
        {
            return;
        }
        // Even one escaped path can exceed a pipe buffer. Never wait on the destination.
        let Ok(flags) = fcntl_getfl(&pipe) else {
            return;
        };
        if fcntl_setfl(&pipe, flags | OFlags::NONBLOCK).is_err() {
            return;
        }
        let source = source.clone();
        let mut sent = 0;
        let deadline = Instant::now() + Duration::from_secs(2);
        let _ = self
            .loop_handle
            .insert_source(Timer::immediate(), move |_, _, state| {
                let Some(drag) = state
                    .file_drag
                    .as_ref()
                    .filter(|drag| drag.source.inner() == &source)
                else {
                    return TimeoutAction::Drop;
                };
                if Instant::now() >= deadline {
                    return TimeoutAction::Drop;
                }
                match pipe.write(&drag.list.as_bytes()[sent..]) {
                    Ok(0) => return TimeoutAction::Drop,
                    Ok(n) => sent += n,
                    Err(err)
                        if matches!(err.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {
                    }
                    Err(_) => return TimeoutAction::Drop,
                }
                if sent == drag.list.len() {
                    TimeoutAction::Drop
                } else {
                    TimeoutAction::ToDuration(Duration::from_millis(10))
                }
            });
    }
}
