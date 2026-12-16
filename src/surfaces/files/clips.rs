use kanade_runtime::{Image, ImageState};

use super::*;
use crate::sources::clipboard::{self, Clipboard, Content, Entry, preview};

pub(super) fn enabled() -> bool {
    crate::modules::on("clipboard-surface")
}

pub(super) fn toggle() {
    let visit = IslandService::read().visit();
    let picking = Lookup::read().of(visit).picker.is_some();
    let mut lookup = Lookup::begin(visit);
    if !picking && enabled() {
        // Freeze the order so a new copy can't take the place of the highlighted item.
        lookup.picker = Some(
            Clipboard::read()
                .entries()
                .iter()
                .map(|entry| entry.id)
                .collect(),
        );
    }
    store(lookup);
}

pub(super) fn entries(ids: &[u64]) -> Vec<Entry> {
    if ids.is_empty() || !enabled() {
        return Vec::new();
    }
    resolve(ids, Clipboard::read().entries())
}

fn resolve(ids: &[u64], history: &[Entry]) -> Vec<Entry> {
    ids.iter()
        .filter_map(|id| history.iter().find(|entry| entry.id == *id).cloned())
        .collect()
}

pub(super) fn activate(id: u64, visit: u64, picking: bool) {
    let Some(entry) = entries(&[id]).pop() else {
        failed(visit, "clip unavailable".into());
        return;
    };
    if picking {
        Shelf::write().stage_clip(id);
        store(Lookup::begin(visit));
    } else if Shelf::read().clips().contains(&id) {
        clipboard::restore(&entry, move |ok| {
            if IslandService::read().visit() != visit {
                return;
            }
            let mut lookup = Lookup::write();
            let mut current = lookup.of(visit);
            if current.picker.is_none() {
                current.message = Some(if ok { "Copied" } else { "Copy failed" }.into());
                *lookup = current;
            }
        });
    }
}

// Bound preview and search work even for a multi-megabyte single word.
fn title(entry: &Entry) -> String {
    match &entry.content {
        Content::Text(text) => {
            let prefix: String = text.chars().take(120).collect();
            let line = prefix.split_whitespace().collect::<Vec<_>>().join(" ");
            if line.is_empty() { "Text".into() } else { line }
        }
        Content::Image { mime, bytes } => format!(
            "Image · {} · {} bytes",
            mime.strip_prefix("image/").unwrap_or(mime),
            bytes.len()
        ),
    }
}

pub(super) fn matches(entry: &Entry, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let title = title(entry).to_lowercase();
    query
        .split_whitespace()
        .all(|term| title.contains(&term.to_lowercase()))
}

fn mark(entry: &Entry) -> Rectangle {
    let tile = Rectangle::new()
        .width(MARK)
        .height(MARK)
        .align_child(Center, Center);
    let color = theme::island().on_surface_variant;
    if let Content::Image { .. } = entry.content {
        preview::request(entry);
        if let Some(path) = preview::path(entry.id) {
            let image = Image::cover(path).thumbnail(64, 64);
            if matches!(image.state(), ImageState::Ready) {
                return tile.fill(image);
            }
        }
        return tile.child(Icon::Picture.on(MARK, color));
    }
    tile.child(Icon::Text.on(MARK, color))
}

pub(super) fn row(entry: &Entry, ring: bool, lookup: &Lookup) -> Rectangle {
    let id = entry.id;
    let visit = lookup.visit;
    let picking = lookup.picker.is_some();
    let action = if picking {
        "Add to shelf"
    } else {
        "Copy to clipboard"
    };
    row_frame(ring)
        .identity(("shelf-clip", id, picking))
        .semantics(|| Semantics::new(Role::Item, action))
        .on_click(super::super::on_left(move || activate(id, visit, picking)))
        .child(
            Row::new(children![
                mark(entry),
                Text::new(title(entry))
                    .size(theme::text::BODY)
                    .color(theme::island().on_surface)
                    .elide(),
                Text::new(action)
                    .size(theme::text::LABEL_SMALL)
                    .color(theme::island().on_surface_variant),
            ])
            .width(Parent)
            .gap(MARK_GAP)
            .align(Center),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_keeps_selection_order_and_skips_forgotten_clips() {
        let text = Entry {
            id: 1,
            content: Content::Text("One\nTwo".into()),
            pinned: false,
        };
        let image = Entry {
            id: 3,
            content: Content::Image {
                mime: "image/png".into(),
                bytes: vec![1, 2].into(),
            },
            pinned: true,
        };
        let rows = resolve(&[3, 2, 1], &[text.clone(), image.clone()]);
        assert_eq!(rows, [image, text]);
        assert!(matches(&rows[0], "PNG image"));
        assert!(matches(&rows[1], "two ONE"));
        assert_eq!(title(&rows[1]), "One Two");
        assert!(resolve(&[3, 1], &[]).is_empty());
    }
}
