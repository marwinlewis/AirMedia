//! Rects egui draws above the video picture.
//!
//! The embedded video is a native child window, so nothing egui paints can appear on top of it.
//! Instead the video window cuts these rects out of itself and egui's own pixels show through.
//! egui areas (popups, menus, tooltips, windows, modals) are found automatically; overlays drawn
//! straight onto a painter (toast, seek-bar time bubble, drop overlay) call [`mark`].

use eframe::egui::{Context, Id, Order, Rect};

fn key() -> Id {
    Id::unique("airmedia_video_overlays")
}

/// Marks `rect` (egui points) as drawn above the video this frame.
pub fn mark(ctx: &Context, rect: Rect) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| {
        let (nr, rects) = d.get_temp_mut_or_default::<(u64, Vec<Rect>)>(key());
        if *nr != frame {
            *nr = frame;
            rects.clear();
        }
        rects.push(rect);
    });
}

/// Every overlay rect of this frame that overlaps `video`, clipped to it.
pub fn collect(ctx: &Context, video: Rect) -> Vec<Rect> {
    let frame = ctx.cumulative_frame_nr();
    let mut rects = ctx
        .data_mut(|d| d.remove_temp::<(u64, Vec<Rect>)>(key()))
        .filter(|(nr, _)| *nr == frame)
        .map(|(_, r)| r)
        .unwrap_or_default();
    ctx.memory(|m| {
        for layer in m.areas().visible_layer_ids() {
            if layer.order == Order::Background {
                continue;
            }
            if let Some(r) = m.area_rect(layer.id) {
                rects.push(r);
            }
        }
    });
    clip_to(rects, video)
}

fn clip_to(mut rects: Vec<Rect>, video: Rect) -> Vec<Rect> {
    rects.retain_mut(|r| {
        *r = r.intersect(video);
        r.is_positive()
    });
    rects
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn clips_and_drops_outside_rects() {
        let video = Rect::from_min_max(pos2(0.0, 50.0), pos2(100.0, 150.0));
        let rects = vec![
            Rect::from_min_max(pos2(10.0, 0.0), pos2(30.0, 60.0)),   // overlaps top edge
            Rect::from_min_max(pos2(10.0, 0.0), pos2(30.0, 40.0)),   // fully above
            Rect::from_min_max(pos2(90.0, 140.0), pos2(200.0, 300.0)), // bottom-right corner
        ];
        let out = clip_to(rects, video);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], Rect::from_min_max(pos2(10.0, 50.0), pos2(30.0, 60.0)));
        assert_eq!(out[1], Rect::from_min_max(pos2(90.0, 140.0), pos2(100.0, 150.0)));
    }

    #[test]
    fn marks_expire_with_the_frame() {
        let ctx = Context::default();
        let video = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
        mark(&ctx, Rect::from_min_max(pos2(10.0, 10.0), pos2(20.0, 20.0)));
        assert_eq!(collect(&ctx, video).len(), 1);
        // Collected marks are consumed.
        assert!(collect(&ctx, video).is_empty());
    }
}
