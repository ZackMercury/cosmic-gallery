//! The Map tab: a canvas that draws the map tiles and the photos from data in memory.
//! Zoom (wheel, anchored at the cursor), pan (drag), click a photo to open it, click
//! a cluster to zoom in on it.

use crate::app::MapState;
use crate::geo;
use crate::map::{
    self, Cluster, MapPoint, TileRect, Viewport, ATTRIBUTION, MAX_ZOOM, TILE_MAX_ZOOM,
};
use crate::message::Message;
use cosmic::iced::widget::canvas::{self, Frame, Path, Stroke, Text};
use cosmic::iced::widget::image::Handle;
use cosmic::iced::{alignment, mouse, Color, Length, Point, Rectangle, Size};
use cosmic::widget::{self, container, text};
use cosmic::Element;
use std::collections::HashMap;
use std::sync::atomic::Ordering;

/// Pixels the pointer may move between press and release and still count as a click.
const CLICK_SLOP_PX: f32 = 4.0;
/// Edge of a photo thumbnail on the map, in pixels.
const THUMB_PX: f32 = 40.0;
/// Coarser and finer tile levels drawn around the current one, so a zoom step shows
/// something at once.
const LEVELS_BELOW: u32 = 3;
const LEVELS_ABOVE: u32 = 1;

const ACCENT: Color = Color::from_rgb(0xD8 as f32 / 255.0, 0x65 as f32 / 255.0, 0.0);
const BACKGROUND: Color = Color::from_rgb(
    0x20 as f32 / 255.0,
    0x20 as f32 / 255.0,
    0x20 as f32 / 255.0,
);
const WHITE: Color = Color::WHITE;

pub fn view<'a>(
    state: &'a MapState,
    progress: &geo::Progress,
    tiles: &'a HashMap<(u32, i64, i64), Handle>,
) -> Element<'a, Message> {
    match state {
        MapState::Idle => centered(text::body("")),
        MapState::Loading => {
            let done = progress.done.load(Ordering::Relaxed);
            let total = progress.total.load(Ordering::Relaxed);
            if total == 0 {
                return centered(text::body("Reading photo locations…"));
            }
            let fraction = done as f32 / total as f32;
            let bar: Element<'_, Message> = cosmic::iced::widget::progress_bar(0.0..=1.0, fraction)
                .length(Length::Fixed(360.0))
                .girth(Length::Fixed(8.0))
                .into();
            centered(
                widget::column::with_children(vec![
                    text::body(format!("Reading photo locations: {done} of {total}")).into(),
                    bar,
                ])
                .spacing(12.0)
                .align_x(alignment::Horizontal::Center),
            )
        }
        MapState::Failed(reason) => centered(text::body(reason.clone())),
        MapState::Ready { points, count } => {
            let caption: Element<'_, Message> = text::body(format!(
                "{count} photos with a location. Private photos are left out. Scroll to zoom, drag to move, click a photo to open it."
            ))
            .into();
            let map: Element<'_, Message> = canvas::Canvas::new(MapProgram {
                points: points.as_slice(),
                tiles,
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
            let attribution: Element<'_, Message> = text::caption(ATTRIBUTION).into();
            widget::column::with_children(vec![caption, map, attribution])
                .spacing(8.0)
                .padding(12.0)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
    }
}

fn centered<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(alignment::Horizontal::Center)
        .align_y(alignment::Vertical::Center)
        .into()
}

/// Canvas state: the view, and the drag in progress.
#[derive(Default)]
pub struct MapCanvasState {
    view: Option<Viewport>,
    drag_from: Option<Point>,
    dragged: bool,
}

pub struct MapProgram<'a> {
    pub points: &'a [MapPoint],
    pub tiles: &'a HashMap<(u32, i64, i64), Handle>,
}

fn canvas_size(bounds: Rectangle) -> (f32, f32) {
    (bounds.width.max(1.0), bounds.height.max(1.0))
}

/// Publishes the view so the app can fetch the tiles it needs.
fn publish(view: Viewport, bounds: Rectangle) -> canvas::Action<Message> {
    let (w, h) = canvas_size(bounds);
    canvas::Action::publish(Message::MapView { view, size: (w, h) })
}

impl canvas::Program<Message, cosmic::Theme, cosmic::Renderer> for MapProgram<'_> {
    type State = MapCanvasState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let (w, h) = canvas_size(bounds);
        // First event after the map appears: fit every photo in the window.
        if state.view.is_none() {
            let positions: Vec<_> = self.points.iter().map(|p| p.pos).collect();
            let v = map::initial(&positions, w as u32, h as u32)?;
            state.view = Some(v);
            return Some(publish(v, bounds));
        }
        let view = state.view?;
        let here = cursor.position_in(bounds);

        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let p = here?;
                state.drag_from = Some(p);
                state.dragged = false;
                None
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let from = state.drag_from?;
                let p = here?;
                let (dx, dy) = (p.x - from.x, p.y - from.y);
                if !state.dragged && dx.abs() < CLICK_SLOP_PX && dy.abs() < CLICK_SLOP_PX {
                    return None;
                }
                state.dragged = true;
                state.drag_from = Some(p);
                let next = map::panned(view, f64::from(dx), f64::from(dy));
                state.view = Some(next);
                Some(publish(next, bounds))
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let was_drag = state.dragged;
                state.drag_from = None;
                state.dragged = false;
                if was_drag {
                    return None;
                }
                // A click: a single photo opens, a cluster zooms in on it.
                let p = here?;
                let groups = map::clusters(self.points, view, w, h);
                let hit = groups.iter().find(|c| hit_cluster(c, p))?;
                // A single photo, or a group that can't separate any further (photos taken
                // at the same spot): open the first one.
                if hit.members.len() == 1 || view.zoom >= MAX_ZOOM {
                    return Some(canvas::Action::publish(Message::MapOpen(hit.members[0])));
                }
                let next = map::zoom_at(
                    view,
                    f64::from(hit.x),
                    f64::from(hit.y),
                    f64::from(w),
                    f64::from(h),
                    true,
                );
                state.view = Some(next);
                Some(publish(next, bounds))
            }
            canvas::Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let p = here?;
                let dy = match delta {
                    mouse::ScrollDelta::Lines { y, .. } | mouse::ScrollDelta::Pixels { y, .. } => {
                        *y
                    }
                };
                if dy == 0.0 {
                    return None;
                }
                let next = map::zoom_at(
                    view,
                    f64::from(p.x),
                    f64::from(p.y),
                    f64::from(w),
                    f64::from(h),
                    dy > 0.0,
                );
                if next == view {
                    return None;
                }
                state.view = Some(next);
                Some(publish(next, bounds))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &cosmic::Renderer,
        _theme: &cosmic::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry<cosmic::Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill(&Path::rectangle(Point::ORIGIN, bounds.size()), BACKGROUND);
        let Some(view) = state.view else {
            return vec![frame.into_geometry()];
        };
        let (w, h) = canvas_size(bounds);

        // Coarse levels first, finer on top, so finer tiles win where they exist.
        let lo = view.zoom.saturating_sub(LEVELS_BELOW);
        let hi = (view.zoom + LEVELS_ABOVE).min(TILE_MAX_ZOOM);
        let lo = lo.min(hi);
        for zl in lo..=hi {
            for t in map::tiles_at(view, w, h, zl) {
                if let Some(handle) = self.tiles.get(&(t.zoom, t.x, t.y)) {
                    draw_tile(&mut frame, &t, handle);
                }
            }
        }

        for c in map::clusters(self.points, view, w, h) {
            draw_cluster(&mut frame, self.points, &c);
        }
        vec![frame.into_geometry()]
    }
}

fn draw_tile(frame: &mut Frame<cosmic::Renderer>, t: &TileRect, handle: &Handle) {
    let [x, y, w, h] = t.rect;
    frame.draw_image(Rectangle::new(Point::new(x, y), Size::new(w, h)), handle);
}

/// Whether a click at `p` lands on the cluster's marker.
fn hit_cluster(c: &Cluster, p: Point) -> bool {
    let half = if c.members.len() > 1 {
        THUMB_PX / 2.0 + 8.0
    } else {
        THUMB_PX / 2.0
    };
    (p.x - c.x).abs() <= half && (p.y - c.y).abs() <= half
}

/// A photo marker: its thumbnail with a white frame, or a dot when there's no
/// thumbnail. Several photos show their count in a badge.
fn draw_cluster(frame: &mut Frame<cosmic::Renderer>, points: &[MapPoint], c: &Cluster) {
    let center = Point::new(c.x, c.y);
    let thumb = c.members.iter().find_map(|&i| points[i].thumb.as_ref());
    match thumb {
        Some(handle) => {
            let origin = Point::new(c.x - THUMB_PX / 2.0, c.y - THUMB_PX / 2.0);
            frame.draw_image(
                Rectangle::new(origin, Size::new(THUMB_PX, THUMB_PX)),
                handle,
            );
            let edge = Path::rectangle(origin, Size::new(THUMB_PX, THUMB_PX));
            frame.stroke(&edge, Stroke::default().with_color(WHITE).with_width(2.0));
        }
        None => {
            frame.fill(&Path::circle(center, 6.0), ACCENT);
            frame.stroke(
                &Path::circle(center, 6.0),
                Stroke::default().with_color(WHITE).with_width(1.5),
            );
        }
    }
    if c.members.len() > 1 {
        let badge = Point::new(c.x + THUMB_PX / 2.0, c.y - THUMB_PX / 2.0);
        frame.fill(&Path::circle(badge, 9.0), ACCENT);
        frame.fill_text(Text {
            content: c.members.len().to_string(),
            position: Point::new(badge.x - 7.0, badge.y - 7.0),
            color: WHITE,
            size: 12.0.into(),
            ..Text::default()
        });
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use crate::geo::LatLon;
    use crate::map::TILE_PX;
    use crate::message::Message;
    use cosmic::iced::widget::canvas::Program;
    use cosmic::iced::{mouse, Event, Point, Rectangle};

    fn bounds() -> Rectangle {
        Rectangle {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
        }
    }

    fn photo(lat: f64, lon: f64) -> MapPoint {
        MapPoint {
            path: "/x/a.jpg".into(),
            is_video: false,
            pos: LatLon::new(lat, lon).unwrap(),
            thumb: None,
        }
    }

    /// Sends one event at `at` and returns the view the canvas publishes, if any.
    fn send(
        prog: &MapProgram,
        state: &mut MapCanvasState,
        event: Event,
        at: Point,
    ) -> Option<Viewport> {
        let action = prog.update(state, &event, bounds(), mouse::Cursor::Available(at))?;
        match action.into_inner().0? {
            Message::MapView { view, .. } => Some(view),
            _ => None,
        }
    }

    #[test]
    fn wheel_zooms_one_level_per_notch_up_to_the_max() {
        let points = [photo(52.52, 13.405), photo(52.5201, 13.4052)];
        let tiles = HashMap::new();
        let prog = MapProgram {
            points: &points,
            tiles: &tiles,
        };
        let mut state = MapCanvasState::default();
        // The first event fits the photos and publishes that view.
        let start = send(
            &prog,
            &mut state,
            Event::Mouse(mouse::Event::CursorEntered),
            Point::new(400.0, 300.0),
        )
        .expect("initial fit");
        let mut zoom = start.zoom;
        for _ in 0..40 {
            let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
            });
            if let Some(v) = send(&prog, &mut state, wheel, Point::new(400.0, 300.0)) {
                zoom = v.zoom;
            }
        }
        assert_eq!(zoom, map::MAX_ZOOM, "the wheel should reach the max zoom");
    }

    #[test]
    fn drag_moves_the_map_with_the_cursor() {
        // A photo near the centre. After dragging 20 px right, it should sit 20 px further right.
        let p = photo(52.52, 13.405);
        let points = [p.clone()];
        let tiles = HashMap::new();
        let prog = MapProgram {
            points: &points,
            tiles: &tiles,
        };
        let mut state = MapCanvasState::default();
        let v0 = send(
            &prog,
            &mut state,
            Event::Mouse(mouse::Event::CursorEntered),
            Point::new(400.0, 300.0),
        )
        .expect("initial fit");
        let screen_x = |v: Viewport| {
            let (tx, _) = map::project(p.pos.lat, p.pos.lon, v.zoom);
            tx * f64::from(TILE_PX) - (v.cx - 400.0)
        };
        let before = screen_x(v0);

        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        send(&prog, &mut state, press, Point::new(400.0, 300.0));
        let moved = Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(420.0, 300.0),
        });
        let v1 = send(&prog, &mut state, moved, Point::new(420.0, 300.0)).expect("drag publishes");
        let after = screen_x(v1);
        assert!(
            (after - before - 20.0).abs() < 0.01,
            "photo moved {:.3} px for a 20 px drag",
            after - before
        );
    }
}
