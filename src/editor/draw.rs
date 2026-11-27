//! Everything the editor paints: wires, nodes, knobs, dropdowns, the burger menu, and the lists.

use crate::dsp::analyzer::{BINS, FLOOR_DB};
use crate::editor::knob::{self};
use crate::editor::piano::{self};
use crate::nodes::eq;
use crate::nodes::knobs::KnobId;
use crate::nodes::map;
use crate::nodes::viewer::{Live, Mark};
use crate::nodes::{
    Category, FlodeNode, NodeKind, Port, RowShape, Signal, ARROW_CENTER_X, HEADER_HEIGHT,
    ROW_KNOB_DIAMETER, SECTION_HEIGHT, TITLE_INSET,
};
use crate::patch::control::ControlLevels;
use nih_plug_iced::widget::canvas::{Frame, Geometry, LineCap, Path, Stroke, Text};
use nih_plug_iced::{alignment, Color, Point, Rectangle, Vector};

use super::depth::{self, draw_shadow, FLOAT_SHADOW, LIFTED_SHADOW, NODE_SHADOW};
use super::group_ui::{inner_bounds, pane_bounds};
use super::{curve::*, graph::*, logo, menus::*, pane, style::*};

/// Draws one frame of the editor: the wires, the nodes, then the burger menu, key strip, and open
/// lists on top.
pub(super) fn draw_editor(
    graph: &Graph,
    levels: ControlLevels,
    active_notes: [u64; 2],
    output: [f32; 2],
    bounds: Rectangle,
) -> Vec<Geometry> {
    let mut frame = Frame::new(bounds.size());
    let view = graph.view;
    let offset = view.offset;

    // Iced draws all text above all shapes in a frame. Node text under an open overlay would
    // show through it, so node text is hidden inside the overlays. The overlays are kept in
    // editor coordinates. The burger button is in screen coordinates, so it is converted.
    // The key strip covers nodes too, so its area is an overlay as well.
    let mut overlays = vec![
        view.rect_to_world(burger_bounds()),
        view.rect_to_world(piano::strip_bounds(bounds)),
    ];
    // The logo sits over the canvas too, so node text under it is hidden as well. It goes right
    // after the burger button and strip, and `fixed` counts the overlays that are not open menus.
    let logo = logo::logo_bounds(bounds);
    let fixed = overlays.len() + usize::from(logo.is_some());
    if let Some(rect) = logo {
        overlays.push(view.rect_to_world(rect));
    }
    // The burger menu's own top-level list is open whenever any of its nested lists are, so it
    // needs an overlay of its own too.
    if graph.burger_menu {
        overlays.push(view.rect_to_world(burger_list_bounds()));
    }
    if let Some((index, which)) = graph.dropdown_menu {
        let node = &graph.nodes[index];
        if let Some(dropdown) = node.dropdowns().into_iter().find(|d| d.which == which) {
            // The pin labels sit left of the list, so the cover spans the node's full width.
            let list = dropdown_list_bounds(dropdown.bounds, dropdown.labels.len());
            overlays.push(Rectangle {
                x: node.position.x,
                y: list.y,
                width: node.width(),
                height: list.height,
            });
        }
    }
    if let Some(menu) = graph.menu {
        overlays.push(view.rect_to_world(menu_bounds(menu)));
    }
    if let Some(choice) = &graph.drop_choice {
        overlays.push(view.rect_to_world(drop_choice_bounds(bounds, choice.screen)));
    }
    if let Some(category) = graph.category_menu {
        overlays.push(view.rect_to_world(category_list_bounds(bounds, category)));
    }
    if let Some(menu) = &graph.preset_list {
        overlays.push(view.rect_to_world(preset_list_bounds(bounds, &menu.library)));
        if let Some(open) = menu.open {
            overlays.push(view.rect_to_world(submenu_bounds(bounds, &menu.library, open)));
        }
    }
    if let Some(entries) = &graph.group_list {
        overlays.push(view.rect_to_world(group_list_bounds(bounds, entries.len())));
    }
    if let Some(open) = &graph.quick_add {
        let rows = graph.quick_add_picks().len();
        overlays.push(view.rect_to_world(quick_add_bounds(bounds, open.screen, rows)));
    }
    // The number box covers the label text of the node it sits on, which is in editor coordinates.
    if let Some(rect) = graph.knob_entry_bounds() {
        overlays.push(rect);
    }

    // While a group is open, its graph floats in a pane over a dimmed backdrop. The backdrop and
    // the pane's frame come first, so the burger button and the strip draw over them.
    let pane = (graph.group_depth() > 0).then(|| pane_bounds(bounds));
    if let Some(pane) = pane {
        pane::draw_pane(&mut frame, bounds, graph, pane);
    }

    // The nodes and wires are drawn in editor coordinates, then the view scales and moves them.
    // `visible` is the part of the editor in view, in editor coordinates.
    let draw_graph = |frame: &mut Frame, visible: Rectangle| {
        // The dot grid is behind everything.
        depth::draw_grid(frame, visible, view.zoom);

        // Ordinary wires go under the nodes. The wire a dragged node would splice into, and the
        // wire being dragged, go over them so they stay visible.
        let cut = graph.cut_links();
        for (index, connection) in graph.connections.iter().enumerate() {
            if graph.link_target == Some(index) {
                continue;
            }
            if let Some(curve) = graph.link_curve(connection) {
                let color = if cut.contains(connection) {
                    LOOP_WIRE_COLOR
                } else {
                    wire_color(connection.out)
                };
                draw_curve(frame, &curve, color, 2.0);
            }
        }

        // Iced draws all text above all shapes in a frame, so a node drawn later would still
        // have the text of the nodes under it showing through. Each node's text is hidden inside
        // the nodes drawn after it, which also puts the selected node, drawn last, on top.
        let order = graph.draw_order();
        for (position, &index) in order.iter().enumerate() {
            let mut covered = overlays.clone();
            covered.extend(
                order[position + 1..]
                    .iter()
                    .map(|&above| graph.nodes[above].bounds()),
            );
            draw_node(frame, index, graph, levels, &covered);
        }

        if let Some(index) = graph.link_target {
            if let Some(curve) = graph.link_curve(&graph.connections[index]) {
                draw_curve(frame, &curve, HIGHLIGHT_WIRE_COLOR, 4.0);
            }
        }

        if let Interaction::Wiring { from, out, cursor } = graph.interaction {
            if let Some(start) = graph.nodes[from].output_point(out) {
                let color = match out.signal() {
                    Signal::Audio => PENDING_WIRE_COLOR,
                    Signal::Control => CONTROL_COLOR,
                    Signal::Notes => NOTES_COLOR,
                    Signal::Table => TABLE_COLOR,
                };
                draw_curve(frame, &wire_curve(start, cursor), color, 2.0);
            }
        }

        // A wire dragged back from an input runs from the cursor to the input.
        if let Interaction::BackWiring { to, input, cursor } = graph.interaction {
            if let Some(end) = graph.nodes[to].input_point(input) {
                let color = match input.signal() {
                    Signal::Audio => PENDING_WIRE_COLOR,
                    Signal::Control => CONTROL_COLOR,
                    Signal::Notes => NOTES_COLOR,
                    Signal::Table => TABLE_COLOR,
                };
                draw_curve(frame, &wire_curve(cursor, end), color, 2.0);
            }
        }

        for index in graph.selection() {
            draw_selection(frame, &graph.nodes[index]);
        }

        if let (Some(entry), Some(rect)) = (&graph.knob_entry, graph.knob_entry_bounds()) {
            draw_knob_entry(frame, entry, rect, view.zoom);
        }

        if let Interaction::AutoLinking {
            from,
            start,
            cursor,
        } = graph.interaction
        {
            // The node the drag would connect to is outlined, and the line runs to the cursor.
            if let Some(target) = graph.node_at(cursor).filter(|&node| node != from) {
                draw_selection(frame, &graph.nodes[target]);
            }
            frame.stroke(
                &Path::line(start, cursor),
                Stroke::default()
                    .with_color(AUTO_LINK_COLOR)
                    .with_width(3.0)
                    .with_line_cap(LineCap::Round),
            );
            frame.fill(&Path::circle(start, 6.0), AUTO_LINK_COLOR);
        }

        if let Interaction::Boxing { start, cursor } = graph.interaction {
            draw_selection_box(frame, start, cursor);
        }
    };
    match pane {
        None => {
            let screen = Rectangle {
                x: 0.0,
                y: 0.0,
                width: bounds.width,
                height: bounds.height,
            };
            frame.with_save(|frame| {
                frame.translate(offset);
                frame.scale(view.zoom);
                draw_graph(frame, view.rect_to_world(screen));
            });
        }
        // The pane clips its graph, so a node dragged past the edge is cut off. The clip is a
        // frame of its own, which starts at the pane's corner.
        Some(pane) => {
            let inner = inner_bounds(pane);
            frame.with_clip(inner, |frame| {
                frame.translate(Vector::new(offset.x - inner.x, offset.y - inner.y));
                frame.scale(view.zoom);
                draw_graph(frame, view.rect_to_world(inner));
            });
        }
    }

    // The burger button stays fixed on screen. It is drawn after the nodes, so it covers them.
    let burger_hovered = graph.cursor_in && burger_bounds().contains(graph.last_screen);
    draw_burger(&mut frame, burger_hovered, graph.burger_menu);
    if let Some(rect) = logo {
        logo::draw_logo(&mut frame, rect);
    }
    draw_status(&mut frame, bounds, graph);
    super::meter::draw(&mut frame, bounds, output, graph.midi_light);

    let strip = piano::strip_bounds(bounds);
    // Text would show through a menu drawn over the strip, so the strip drops its labels then.
    let strip_world = overlays[1];
    let labels = !overlays[fixed..]
        .iter()
        .any(|overlay| overlaps(overlay, &strip_world));
    piano::draw_strip(
        &mut frame,
        strip,
        &piano::StripView {
            octave: graph.piano.octave(),
            sounding: active_notes,
            pressed: graph.mouse_note,
            computer_keys: graph.mode == EditorMode::Keyboard,
            hover: if graph.cursor_in {
                piano::octave_button_at(strip, graph.last_screen)
            } else {
                None
            },
            labels,
        },
    );
    draw_mode_badge(&mut frame, bounds, graph.mode);

    // The open lists and the menu are drawn over the burger button, in screen coordinates.
    let draw_top = |frame: &mut Frame| {
        frame.with_save(|frame| {
            frame.translate(offset);
            frame.scale(view.zoom);

            if let Some((index, which)) = graph.dropdown_menu {
                let node = &graph.nodes[index];
                if let Some(dropdown) = node.dropdowns().into_iter().find(|d| d.which == which) {
                    let list = dropdown_list_bounds(dropdown.bounds, dropdown.labels.len());
                    let hovered_row = match graph.hover {
                        Some(Hover::Row {
                            node,
                            which: hovered,
                            row,
                        }) if node == index && hovered == which => Some(row),
                        _ => None,
                    };
                    let disabled: Vec<bool> = (0..dropdown.labels.len())
                        .map(|row| graph.dropdown_row_disabled(index, which, row))
                        .collect();
                    draw_list(
                        frame,
                        list,
                        &dropdown.labels,
                        dropdown.selected,
                        hovered_row,
                        &disabled,
                        view.zoom,
                    );
                }
            }
        });

        // The right-click menu is in screen coordinates, so it keeps one size at any zoom.
        if let Some(menu) = graph.menu {
            if let Some(node) = graph.nodes.get(menu.node) {
                let hovered_row = if graph.cursor_in {
                    menu_item_at(menu, graph.last_screen)
                        .and_then(|item| menu.items.iter().position(|&i| i == item))
                } else {
                    None
                };
                draw_menu(frame, menu, node, hovered_row);
            }
        }

        if graph.burger_menu {
            draw_burger_menu(frame, graph);
        }
        if let Some(category) = graph.category_menu {
            draw_category_list(frame, bounds, category, graph);
        }
        draw_preset_list(frame, bounds, graph);
        draw_group_list(frame, bounds, graph);
        if graph.quick_add.is_some() {
            draw_quick_add(frame, bounds, graph);
        }
        draw_drop_choice(frame, bounds, graph);
        pane::draw_rename(frame, bounds, graph);
    };
    // A pane's graph is a layer of its own, which sits over everything drawn so far. The menus
    // and lists have to sit over the pane, so they go in a layer after it.
    if pane.is_some() {
        frame.with_clip(
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: bounds.width,
                height: bounds.height,
            },
            draw_top,
        );
    } else {
        draw_top(&mut frame);
    }

    vec![frame.into_geometry()]
}

/// Audio is grey, control is green, and notes are purple.
pub(super) fn wire_color(out: Port) -> Color {
    match out.signal() {
        Signal::Audio => WIRE_COLOR,
        Signal::Control => CONTROL_COLOR,
        Signal::Notes => NOTES_COLOR,
        Signal::Table => TABLE_COLOR,
    }
}

/// How far a header moves from the neutral grey toward its signal's wire color. Small enough
/// that the header stays a dark slate and the title stays easy to read.
const HEADER_TINT: f32 = 0.28;

/// A node header's color: `neutral`, moved toward the wire color of the signal the node mainly
/// makes. Audio and nodes with no main signal keep `neutral`.
pub(super) fn header_tint(neutral: Color, signal: Option<Signal>) -> Color {
    let target = match signal {
        Some(Signal::Control) => CONTROL_COLOR,
        Some(Signal::Notes) => NOTES_COLOR,
        Some(Signal::Table) => TABLE_COLOR,
        Some(Signal::Audio) | None => return neutral,
    };
    let mix = |from: f32, to: f32| from + (to - from) * HEADER_TINT;
    Color {
        r: mix(neutral.r, target.r),
        g: mix(neutral.g, target.g),
        b: mix(neutral.b, target.b),
        a: neutral.a,
    }
}

/// The four points of a wire's cubic curve. Control points stay out from the pins so a wire
/// leaves and enters level, up to 60 pixels, but never farther than half the wire's length. A
/// longer reach on a short wire makes the handles cross and kink the curve.
pub(super) fn wire_curve(from: Point, to: Point) -> [Point; 4] {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let length = dx.hypot(dy);
    let reach = (dx.abs() * 0.5).max((length * 0.5).min(MIN_WIRE_REACH));
    [
        from,
        Point::new(from.x + reach, from.y),
        Point::new(to.x - reach, to.y),
        to,
    ]
}

pub(super) fn bezier_point(curve: &[Point; 4], t: f32) -> Point {
    let u = 1.0 - t;
    let a = u * u * u;
    let b = 3.0 * u * u * t;
    let c = 3.0 * u * t * t;
    let d = t * t * t;
    Point::new(
        a * curve[0].x + b * curve[1].x + c * curve[2].x + d * curve[3].x,
        a * curve[0].y + b * curve[1].y + c * curve[2].y + d * curve[3].y,
    )
}

pub(super) fn draw_curve(frame: &mut Frame, curve: &[Point; 4], color: Color, width: f32) {
    let [p0, p1, p2, p3] = *curve;
    let path = Path::new(|builder| {
        builder.move_to(p0);
        builder.bezier_curve_to(p1, p2, p3);
    });
    // A faint, wider copy of the wire's own color under it gives it a soft halo.
    for (extra, alpha) in WIRE_GLOW {
        frame.stroke(
            &path,
            Stroke::default()
                .with_color(Color { a: alpha, ..color })
                .with_width(width + extra)
                .with_line_cap(LineCap::Round),
        );
    }
    frame.stroke(
        &path,
        Stroke::default()
            .with_color(color)
            .with_width(width)
            .with_line_cap(LineCap::Round),
    );
}

/// The halo around a wire: how much wider than the wire each layer is, and its opacity. The
/// widest layer is the faintest.
const WIRE_GLOW: [(f32, f32); 2] = [(6.0, 0.04), (3.0, 0.08)];

/// The header tag of an LFO or envelope that is past the limit and so makes no signal.
pub(super) fn over_limit_label(graph: &Graph, index: usize) -> Option<&'static str> {
    let running = match graph.nodes[index].kind {
        NodeKind::Lfo => graph.lfo_index(index).is_some(),
        NodeKind::Envelope => graph.envelope_index(index).is_some(),
        NodeKind::Input | NodeKind::Arpeggiator => graph.note_source_index(index).is_some(),
        _ => true,
    };
    (!running).then_some("Over limit")
}

pub(super) fn draw_node(
    frame: &mut Frame,
    index: usize,
    graph: &Graph,
    levels: ControlLevels,
    covered: &[Rectangle],
) {
    let node = &graph.nodes[index];
    let zoom = graph.view.zoom;
    let bounds = node.bounds();
    // A muted or bypassed node is darker, and says which in its header. So is an LFO or envelope
    // past the ones the audio thread runs, since it makes no signal.
    let off = node
        .bypass_label()
        .or_else(|| over_limit_label(graph, index));
    let (body_color, header_color) = if off.is_some() {
        (
            NODE_OFF_BODY_COLOR,
            header_tint(NODE_OFF_HEADER_COLOR, node.kind.main_signal()),
        )
    } else {
        (
            NODE_BODY_COLOR,
            header_tint(NODE_HEADER_COLOR, node.kind.main_signal()),
        )
    };
    // The selected node sits higher, so its shadow is bigger.
    let shadow = if graph.is_selected(index) {
        LIFTED_SHADOW
    } else {
        NODE_SHADOW
    };
    draw_shadow(frame, bounds, CORNER_RADIUS, shadow);
    frame.fill(&rounded_rect(bounds, CORNER_RADIUS), body_color);

    // The header is a rounded rectangle with its bottom corners squared off.
    let header = node.header_bounds();
    frame.fill(&rounded_rect(header, CORNER_RADIUS), header_color);
    frame.fill(
        &Path::rectangle(
            Point::new(header.x, header.y + header.height - CORNER_RADIUS),
            nih_plug_iced::Size::new(header.width, CORNER_RADIUS),
        ),
        header_color,
    );

    // A faint edge all round, and a brighter line along the top of the header, so the node
    // catches a little light.
    frame.stroke(
        &rounded_rect(bounds, CORNER_RADIUS),
        Stroke::default()
            .with_color(Color {
                a: 0.06,
                ..Color::WHITE
            })
            .with_width(1.0),
    );
    frame.stroke(
        &Path::line(
            Point::new(header.x + CORNER_RADIUS, header.y + 0.5),
            Point::new(header.x + header.width - CORNER_RADIUS, header.y + 0.5),
        ),
        Stroke::default()
            .with_color(Color {
                a: 0.12,
                ..Color::WHITE
            })
            .with_width(1.0),
    );

    draw_text(
        frame,
        covered,
        zoom,
        Text {
            content: node.label().into_owned(),
            position: Point::new(header.x + TITLE_INSET, header.y + HEADER_HEIGHT / 2.0),
            color: if off.is_some() {
                DIM_TEXT_COLOR
            } else {
                TEXT_COLOR
            },
            size: 14.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        },
    );
    if let Some(label) = off {
        draw_text(
            frame,
            covered,
            zoom,
            Text {
                content: label.to_string(),
                position: Point::new(
                    header.x + header.width - 10.0,
                    header.y + HEADER_HEIGHT / 2.0,
                ),
                color: DIM_TEXT_COLOR,
                size: 10.0,
                horizontal_alignment: alignment::Horizontal::Right,
                vertical_alignment: alignment::Vertical::Center,
                ..Text::default()
            },
        );
    }

    draw_collapse_arrow(frame, node);
    draw_open_glyph(frame, node);

    // Each row has an optional input pin on the left edge, a knob with its name and value, and an
    // optional output pin on the right edge. A row in a folded section, or in a collapsed node,
    // keeps only its pins, packed close together, and wires still attach to them.
    let places = node.row_places();
    for (row_index, row) in node.rows().iter().enumerate() {
        let place = places[row_index];
        let y = node.position.y + place.y;
        let left = node.position.x;
        let right = node.position.x + node.width();

        match place.shape {
            RowShape::Hidden => continue,
            RowShape::SectionHeader(n) => {
                draw_section_header(frame, node, n, y, covered, zoom);
                continue;
            }
            RowShape::Packed => {
                if let Some(port) = row.input {
                    draw_packed_pin_dot(frame, Point::new(left, y), port);
                }
                if let Some(port) = row.output {
                    draw_packed_pin_dot(frame, Point::new(right, y), port);
                }
                continue;
            }
            RowShape::Full => {}
        }

        if let Some(id) = row.knob {
            let driven = graph.is_driven(index, id);
            let text_color = if driven { DIM_TEXT_COLOR } else { TEXT_COLOR };
            draw_text(
                frame,
                covered,
                zoom,
                Text {
                    content: if node.kind == NodeKind::Macro {
                        super::group_ui::cut(
                            &node.knob_name(id),
                            super::group_ui::MACRO_NAME_MAX_LEN,
                        )
                    } else if matches!(node.kind, NodeKind::Group | NodeKind::GroupInput) {
                        // The output pin's name shares the row, so a face name is shorter.
                        super::group_ui::cut(&node.knob_name(id), 9)
                    } else {
                        id.name().to_string()
                    },
                    position: Point::new(left + PIN_LABEL_INSET, y + NAME_OFFSET),
                    color: text_color,
                    size: PIN_LABEL_SIZE,
                    vertical_alignment: alignment::Vertical::Center,
                    ..Text::default()
                },
            );
            draw_text(
                frame,
                covered,
                zoom,
                Text {
                    content: node.knob_format(id, node.value(id)),
                    position: Point::new(left + PIN_LABEL_INSET, y + VALUE_OFFSET),
                    color: text_color,
                    size: PIN_LABEL_SIZE,
                    vertical_alignment: alignment::Vertical::Center,
                    ..Text::default()
                },
            );
        }

        if let Some(port) = row.input {
            let point = Point::new(left, y);
            draw_pin_dot(frame, point, port);
            // A pin with no knob to name it draws its own label, such as "Shape" or "A". A pin on
            // a dropdown's row has no room for one.
            if row.knob.is_none() && row.control.is_none() {
                if let Some(label) = pin_label(node, port, false) {
                    draw_text(
                        frame,
                        covered,
                        zoom,
                        Text {
                            content: label,
                            position: Point::new(point.x + PIN_LABEL_INSET, point.y),
                            color: pin_label_color(port),
                            size: PIN_LABEL_SIZE,
                            vertical_alignment: alignment::Vertical::Center,
                            ..Text::default()
                        },
                    );
                }
            }
        }

        if let Some(port) = row.output {
            let point = Point::new(right, y);
            draw_pin_dot(frame, point, port);
            // The input edge node's knob already names its pin.
            let named_by_knob = row.knob.is_some() && node.kind == NodeKind::GroupInput;
            if let Some(label) = pin_label(node, port, true).filter(|_| !named_by_knob) {
                draw_text(
                    frame,
                    covered,
                    zoom,
                    Text {
                        content: label,
                        position: Point::new(point.x - PIN_LABEL_INSET, point.y),
                        color: pin_label_color(port),
                        size: PIN_LABEL_SIZE,
                        horizontal_alignment: alignment::Horizontal::Right,
                        vertical_alignment: alignment::Vertical::Center,
                        ..Text::default()
                    },
                );
            }
        }
    }

    // A collapsed node is its header and its pins, and nothing below them.
    if node.collapsed {
        return;
    }

    {
        let labels = node.switch_labels();
        for (index, label) in labels.iter().enumerate() {
            if node.switch_shown(index) {
                draw_switch(frame, node, index, label, covered, zoom);
            }
        }
    }

    for dropdown in node.dropdowns() {
        let hovered = graph.hover
            == Some(Hover::Button {
                node: index,
                which: dropdown.which,
            });
        // A chosen value that can't work right now, such as FM on a mix that runs on the bus,
        // shows dimmed.
        let dim = graph.dropdown_row_disabled(index, dropdown.which, dropdown.selected);
        draw_dropdown(
            frame,
            dropdown.bounds,
            dropdown.name,
            dropdown.labels[dropdown.selected],
            hovered,
            dim,
            zoom,
            covered,
        );
    }

    if let Some(bounds) = node.sample_button_bounds() {
        let label = node
            .sample_path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Load sample...".to_string());
        let label = super::menus::shorten(&label);
        draw_dropdown(frame, bounds, "Sample", &label, false, false, zoom, covered);
    }

    if node.has_curve() {
        draw_map_curve(frame, index, graph, levels);
    }

    if node.has_viewer() {
        draw_viewer(frame, index, graph, levels);
    }

    if node.eq_bounds().is_some() {
        draw_eq(frame, index, graph, levels, covered, zoom);
    }

    if node.monitor_bounds().is_some() {
        super::monitor::draw_monitor(frame, index, graph, covered, zoom);
    }

    if node.ramp_bounds().is_some() {
        draw_ramp(frame, index, graph, levels, covered, zoom);
    }

    for slot in node.knob_slots() {
        let route = if slot.pinned {
            graph.control_route(index, slot.id)
        } else {
            None
        };
        // A driven knob shows the value its control route sets for the live signal. Its own value
        // is ignored while it's driven.
        let value = match route {
            Some(route) => route.apply(&levels),
            None => node.value(slot.id),
        };
        knob::draw(
            frame,
            slot.center,
            ROW_KNOB_DIAMETER,
            value,
            route.is_some() || (slot.pinned && graph.is_driven(index, slot.id)),
        );
    }
}

/// The header of a section: a band across the node with an arrow and the section's title. The
/// arrow points down when the section is open and right when it is folded.
pub(super) fn draw_section_header(
    frame: &mut Frame,
    node: &FlodeNode,
    section: usize,
    y: f32,
    covered: &[Rectangle],
    zoom: f32,
) {
    let left = node.position.x;
    let band = Rectangle {
        x: left + 6.0,
        y: y - SECTION_HEIGHT / 2.0 + 2.0,
        width: node.width() - 12.0,
        height: SECTION_HEIGHT - 4.0,
    };
    frame.fill(&rounded_rect(band, DROPDOWN_CORNER_RADIUS), SECTION_COLOR);

    let folded = node.section_collapsed(section);
    let x = left + SECTION_ARROW_X;
    let arrow = if folded {
        Path::new(|builder| {
            builder.move_to(Point::new(x - 2.0, y - 3.5));
            builder.line_to(Point::new(x + 2.5, y));
            builder.line_to(Point::new(x - 2.0, y + 3.5));
            builder.close();
        })
    } else {
        Path::new(|builder| {
            builder.move_to(Point::new(x - 3.5, y - 2.0));
            builder.line_to(Point::new(x + 3.5, y - 2.0));
            builder.line_to(Point::new(x, y + 2.5));
            builder.close();
        })
    };
    frame.fill(&arrow, SECTION_TEXT_COLOR);

    let title = node
        .kind
        .behavior()
        .sections()
        .get(section)
        .map_or("", |section| section.title);
    draw_text(
        frame,
        covered,
        zoom,
        Text {
            content: title.to_string(),
            position: Point::new(left + SECTION_ARROW_X + 12.0, y),
            color: SECTION_TEXT_COLOR,
            size: 12.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        },
    );
}

/// The arrow in the header. It points down when the node is open and right when it is collapsed.
pub(super) fn draw_collapse_arrow(frame: &mut Frame, node: &FlodeNode) {
    let x = node.position.x + ARROW_CENTER_X;
    let y = node.position.y + HEADER_HEIGHT / 2.0;
    let path = if node.collapsed {
        Path::new(|builder| {
            builder.move_to(Point::new(x - 2.5, y - 4.0));
            builder.line_to(Point::new(x + 3.0, y));
            builder.line_to(Point::new(x - 2.5, y + 4.0));
            builder.close();
        })
    } else {
        Path::new(|builder| {
            builder.move_to(Point::new(x - 4.0, y - 2.5));
            builder.line_to(Point::new(x + 4.0, y - 2.5));
            builder.line_to(Point::new(x, y + 3.0));
            builder.close();
        })
    };
    frame.fill(&path, TEXT_COLOR);
}

/// The most characters of a group pin's name drawn beside it. The two sides of a group node share
/// a row, so a name has to leave the other side room.
const PIN_NAME_CHARS: usize = 10;

/// The name drawn beside a pin, if it has one. A pin of a group shows its own name, and the empty
/// pin below them says what a wire dropped on it does. `output` says which edge the pin is on.
fn pin_label(node: &FlodeNode, port: Port, output: bool) -> Option<String> {
    if port == Port::NewPin {
        return Some("New pin".to_string());
    }
    let fixed = if output {
        port.output_label()
    } else {
        port.input_label()
    };
    fixed.map(str::to_string).or_else(|| {
        node.pin_name(port, output)
            .map(|name| super::group_ui::cut(name, PIN_NAME_CHARS))
    })
}

/// The empty pin's label is dim, since it names nothing yet.
fn pin_label_color(port: Port) -> Color {
    if port == Port::NewPin {
        DIM_TEXT_COLOR
    } else {
        TEXT_COLOR
    }
}

/// The small glyph in a group node's header that says it opens: a box with an arrow leaving its
/// corner.
fn draw_open_glyph(frame: &mut Frame, node: &FlodeNode) {
    let Some(area) = super::group_ui::open_glyph_bounds(node) else {
        return;
    };
    let color = Color {
        a: 0.75,
        ..TEXT_COLOR
    };
    let box_area = Rectangle {
        x: area.x + 1.0,
        y: area.y + 3.0,
        width: area.width - 4.0,
        height: area.height - 4.0,
    };
    frame.stroke(
        &rounded_rect(box_area, 2.0),
        Stroke::default().with_color(color).with_width(1.2),
    );
    let tip = Point::new(area.x + area.width - 1.0, area.y + 1.0);
    frame.stroke(
        &Path::line(Point::new(tip.x - 6.0, tip.y + 6.0), tip),
        Stroke::default()
            .with_color(color)
            .with_width(1.4)
            .with_line_cap(LineCap::Round),
    );
    frame.fill(
        &Path::new(|builder| {
            builder.move_to(Point::new(tip.x - 5.0, tip.y));
            builder.line_to(tip);
            builder.line_to(Point::new(tip.x, tip.y + 5.0));
            builder.close();
        }),
        color,
    );
}

/// A pin without its label. Audio pins are grey and big, control pins are green, and notes pins
/// are purple. The last two are the smaller size. The empty pin of a group's edge node is a dim
/// ring.
pub(super) fn draw_pin_dot(frame: &mut Frame, point: Point, port: Port) {
    if port == Port::NewPin {
        frame.stroke(
            &Path::circle(point, PIN_RADIUS - 0.5),
            Stroke::default().with_color(DIM_TEXT_COLOR).with_width(1.2),
        );
        return;
    }
    match port.signal() {
        Signal::Audio => frame.fill(&Path::circle(point, PIN_RADIUS), TERMINAL_COLOR),
        Signal::Control => frame.fill(&Path::circle(point, CONTROL_PIN_RADIUS), CONTROL_COLOR),
        Signal::Notes => frame.fill(&Path::circle(point, CONTROL_PIN_RADIUS), NOTES_COLOR),
        Signal::Table => draw_table_pin(frame, point, port, PIN_RADIUS + 1.0),
    }
}

/// A table pin: a diamond in the table color. A frame input of a wavetable node is a ring with its
/// slot's color at the center, so the ring says it takes a table and the center says which slot.
fn draw_table_pin(frame: &mut Frame, point: Point, port: Port, radius: f32) {
    let diamond = Path::new(|builder| {
        builder.move_to(Point::new(point.x, point.y - radius));
        builder.line_to(Point::new(point.x + radius, point.y));
        builder.line_to(Point::new(point.x, point.y + radius));
        builder.line_to(Point::new(point.x - radius, point.y));
        builder.close();
    });
    match port {
        Port::Frame(slot) => {
            frame.stroke(
                &diamond,
                Stroke::default().with_color(TABLE_COLOR).with_width(2.0),
            );
            let center = FRAME_COLORS[slot.min(FRAME_COLORS.len() - 1)];
            frame.fill(&Path::circle(point, radius * 0.38), center);
        }
        _ => frame.fill(&diamond, TABLE_COLOR),
    }
}

/// A pin of a folded section or node: the same colors as an ordinary pin, but smaller, so a tight
/// stack of them does not run together.
pub(super) fn draw_packed_pin_dot(frame: &mut Frame, point: Point, port: Port) {
    match port.signal() {
        Signal::Audio => frame.fill(
            &Path::circle(point, PACKED_PIN_RADIUS + 0.5),
            TERMINAL_COLOR,
        ),
        Signal::Control => frame.fill(&Path::circle(point, PACKED_PIN_RADIUS), CONTROL_COLOR),
        Signal::Notes => frame.fill(&Path::circle(point, PACKED_PIN_RADIUS), NOTES_COLOR),
        Signal::Table => draw_table_pin(frame, point, port, PACKED_PIN_RADIUS + 1.0),
    }
}

/// Draws node text unless its position is inside an overlay that covers the node.
pub(super) fn draw_text(frame: &mut Frame, covered: &[Rectangle], zoom: f32, mut text: Text) {
    let area = text_area(&text);
    text.size *= zoom;
    if !covered.iter().any(|rect| overlaps(rect, &area)) {
        frame.fill_text(text);
    }
}

/// The rectangle a piece of text takes, roughly, in the units of its position and size. The font
/// is proportional, so the width is an estimate from the character count. A label that touches a
/// covering rectangle is hidden whole, so no half of it shows through.
pub(super) fn text_area(text: &Text) -> Rectangle {
    const CHARACTER_WIDTH: f32 = 0.55;
    const LINE_HEIGHT: f32 = 1.2;
    let width = text.content.chars().count() as f32 * text.size * CHARACTER_WIDTH;
    let height = text.size * LINE_HEIGHT;
    let x = match text.horizontal_alignment {
        alignment::Horizontal::Left => text.position.x,
        alignment::Horizontal::Center => text.position.x - width / 2.0,
        alignment::Horizontal::Right => text.position.x - width,
    };
    let y = match text.vertical_alignment {
        alignment::Vertical::Top => text.position.y,
        alignment::Vertical::Center => text.position.y - height / 2.0,
        alignment::Vertical::Bottom => text.position.y - height,
    };
    Rectangle {
        x,
        y,
        width,
        height,
    }
}

/// True if the two rectangles share any area.
pub(super) fn overlaps(a: &Rectangle, b: &Rectangle) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// The transfer curve of a map: the mapping line, its two handles, and a dot where the live input
/// lands on the curve.
pub(super) fn draw_map_curve(
    frame: &mut Frame,
    index: usize,
    graph: &Graph,
    levels: ControlLevels,
) {
    let node = &graph.nodes[index];
    let bounds = node.curve_bounds();
    frame.fill(
        &rounded_rect(bounds, DROPDOWN_CORNER_RADIUS),
        DROPDOWN_COLOR,
    );

    // The curve reads the live values, so a value a wire drives moves it and its handle.
    let live = live_knobs(graph, index, &levels);
    let stage = map::live_stage(node, &live);
    // A bipolar map is a center and a range, so a faint line marks the center of the swing.
    if map::bipolar(node) {
        let (low, high) = map::output_ends(node, &live);
        let center = ((low + high) / 2.0 + map::offset(node, &live)).clamp(0.0, 1.0);
        let y = bounds.y + (1.0 - center) * bounds.height;
        frame.stroke(
            &Path::line(
                Point::new(bounds.x, y),
                Point::new(bounds.x + bounds.width, y),
            ),
            Stroke::default()
                .with_color(Color {
                    a: 0.2,
                    ..TEXT_COLOR
                })
                .with_width(1.0),
        );
    }
    let line = Path::new(|builder| {
        for i in 0..=CURVE_SAMPLES {
            let x = i as f32 / CURVE_SAMPLES as f32;
            let y = stage.apply(x);
            let point = Point::new(
                bounds.x + x * bounds.width,
                bounds.y + (1.0 - y) * bounds.height,
            );
            if i == 0 {
                builder.move_to(point);
            } else {
                builder.line_to(point);
            }
        }
    });
    frame.stroke(
        &line,
        Stroke::default()
            .with_color(TEXT_COLOR)
            .with_width(1.5)
            .with_line_cap(LineCap::Round),
    );

    for handle in map_handles(node, &live) {
        frame.fill(&Path::circle(handle, 4.0), TEXT_COLOR);
    }

    if let Some(input) = graph.map_input_level(index, &levels) {
        let output = stage.apply(input);
        let dot = Point::new(
            bounds.x + input * bounds.width,
            bounds.y + (1.0 - output) * bounds.height,
        );
        frame.fill(&Path::circle(dot, 3.5), piano::SOUNDING_DOT_COLOR);
    }
}

/// The knob values a node's viewer reads: the node's own, except for a knob a control wire drives,
/// which reads that wire's live level. This is what makes the shape move with a knob or its wire.
pub(super) fn live_knobs(graph: &Graph, index: usize, levels: &ControlLevels) -> Live {
    let node = &graph.nodes[index];
    let pinned: Vec<KnobId> = node
        .rows()
        .iter()
        .filter_map(|row| match row.input {
            Some(Port::Knob(id)) => Some(id),
            _ => None,
        })
        .collect();
    let mut live = Live::new(node, |id| {
        if pinned.contains(&id) {
            graph
                .control_route(index, id)
                .map(|route| route.apply(levels))
        } else {
            None
        }
    });
    // An envelope, an LFO, and a Sampler also say where their signal is, for the viewer's cursor.
    match node.kind {
        NodeKind::Envelope => {
            if let Some(slot) = graph.envelope_index(index) {
                if let Some(phase) = levels.envelope_phase[slot] {
                    live = live.with_envelope(phase, levels.envelope[slot]);
                }
            }
        }
        NodeKind::Lfo => {
            if let Some(slot) = graph.lfo_index(index) {
                live = live.with_lfo(levels.lfo_phase[slot], levels.lfo[slot]);
            }
        }
        NodeKind::Sampler => {
            if let Some(slot) = graph.sampler_index(index) {
                if let Some(position) = levels.sampler_position[slot] {
                    live = live.with_sampler(position);
                }
            }
        }
        NodeKind::Oscillator => {
            let cycle = graph.with_flat(index, |wiring, node| wiring.table_wave(node, levels));
            if let Some(cycle) = cycle.flatten() {
                live = live.with_table(cycle);
            }
        }
        _ => {}
    }
    live
}

/// A node's viewer: a box with the shape the node's kind traces in it. Only the handles of an
/// envelope and of a custom LFO curve are clickable.
pub(super) fn draw_viewer(frame: &mut Frame, index: usize, graph: &Graph, levels: ControlLevels) {
    let node = &graph.nodes[index];
    let Some(bounds) = node.viewer_bounds() else {
        return;
    };
    frame.fill(
        &rounded_rect(bounds, DROPDOWN_CORNER_RADIUS),
        DROPDOWN_COLOR,
    );

    // A faint midline, so a shape around zero reads as one.
    let mid = bounds.y + bounds.height / 2.0;
    frame.stroke(
        &Path::line(
            Point::new(bounds.x, mid),
            Point::new(bounds.x + bounds.width, mid),
        ),
        Stroke::default()
            .with_color(Color {
                a: 0.12,
                ..TEXT_COLOR
            })
            .with_width(1.0),
    );

    let live = live_knobs(graph, index, &levels);
    let Some(trace) = node.trace(&live) else {
        return;
    };
    let at = |i: usize, y: f32| {
        let x = i as f32 / trace.points.len().saturating_sub(1).max(1) as f32;
        Point::new(
            bounds.x + x * bounds.width,
            bounds.y + (1.0 - y) * bounds.height,
        )
    };

    for marker in &trace.markers {
        let x = bounds.x + marker.clamp(0.0, 1.0) * bounds.width;
        frame.stroke(
            &Path::line(
                Point::new(x, bounds.y),
                Point::new(x, bounds.y + bounds.height),
            ),
            Stroke::default()
                .with_color(Color {
                    a: 0.25,
                    ..TEXT_COLOR
                })
                .with_width(1.0),
        );
    }

    for (position, mark) in &trace.marks {
        let x = bounds.x + position.clamp(0.0, 1.0) * bounds.width;
        let color = match mark {
            Mark::Start => Color {
                r: 0.4,
                g: 0.85,
                b: 0.5,
                a: 0.9,
            },
            Mark::LoopStart => Color {
                r: 0.95,
                g: 0.75,
                b: 0.25,
                a: 0.9,
            },
            Mark::LoopEnd => Color {
                r: 0.95,
                g: 0.35,
                b: 0.35,
                a: 0.9,
            },
        };
        frame.stroke(
            &Path::line(
                Point::new(x, bounds.y),
                Point::new(x, bounds.y + bounds.height),
            ),
            Stroke::default().with_color(color).with_width(1.5),
        );
    }

    if trace.points.len() < 2 {
        return;
    }
    if trace.fill {
        let area = Path::new(|builder| {
            builder.move_to(Point::new(bounds.x, bounds.y + bounds.height));
            for (i, y) in trace.points.iter().enumerate() {
                builder.line_to(at(i, *y));
            }
            builder.line_to(Point::new(
                bounds.x + bounds.width,
                bounds.y + bounds.height,
            ));
            builder.close();
        });
        frame.fill(
            &area,
            Color {
                a: 0.15,
                ..TEXT_COLOR
            },
        );
    }
    let line = Path::new(|builder| {
        for (i, y) in trace.points.iter().enumerate() {
            if i == 0 {
                builder.move_to(at(i, *y));
            } else {
                builder.line_to(at(i, *y));
            }
        }
    });
    frame.stroke(
        &line,
        Stroke::default()
            .with_color(TEXT_COLOR)
            .with_width(1.5)
            .with_line_cap(LineCap::Round),
    );

    // An envelope's curve has a handle at the end of each stage, drawn like the EQ's points.
    if let Some(handles) = envelope_handles(node, &live) {
        for (handle, center) in handles.iter().enumerate() {
            let held = graph.interaction
                == Interaction::EnvelopeHandle {
                    node: index,
                    handle,
                };
            frame.fill(
                &Path::circle(*center, if held { 5.5 } else { 4.5 }),
                TEXT_COLOR,
            );
        }
    }

    // An LFO on Custom has a handle at each point of its curve, in the same style.
    if let Some(handles) = lfo_handles(node) {
        for (point, center) in handles.iter().enumerate() {
            let held = graph.interaction == Interaction::LfoPoint { node: index, point };
            frame.fill(
                &Path::circle(*center, if held { 5.5 } else { 4.5 }),
                TEXT_COLOR,
            );
        }
    }

    // The live signal. A waveform shows it as a sweeping playhead line; every other shape as the
    // dot the map's curve also uses.
    if let Some((x, y)) = trace.cursor {
        let x = bounds.x + x.clamp(0.0, 1.0) * bounds.width;
        if trace.cursor_line {
            frame.stroke(
                &Path::line(
                    Point::new(x, bounds.y),
                    Point::new(x, bounds.y + bounds.height),
                ),
                Stroke::default().with_color(PLAYHEAD_COLOR).with_width(1.5),
            );
        } else {
            let dot = Point::new(x, bounds.y + (1.0 - y.clamp(0.0, 1.0)) * bounds.height);
            frame.fill(&Path::circle(dot, 3.5), piano::SOUNDING_DOT_COLOR);
        }
    }
}

/// The text on a ramp region, dark so it reads on any of the slot colors.
const RAMP_TEXT_COLOR: Color = Color::from_rgb(0.08, 0.08, 0.11);

/// A wavetable node's ramp: a colored region for each connected frame input, a handle between
/// regions, the blend zones as a faint band, and a dot where Position is. The region and pin of
/// the slot the cursor links light together.
pub(super) fn draw_ramp(
    frame: &mut Frame,
    index: usize,
    graph: &Graph,
    levels: ControlLevels,
    covered: &[Rectangle],
    zoom: f32,
) {
    let Some(layout) = super::ramp::ramp_layout(graph, index) else {
        return;
    };
    let node = &graph.nodes[index];
    let bar = layout.bar;
    let lit = graph
        .cursor_in
        .then_some(graph.ramp_hover)
        .flatten()
        .filter(|(hovered, _)| *hovered == index)
        .map(|(_, slot)| slot);

    frame.fill(&rounded_rect(bar, 3.0), DROPDOWN_COLOR);
    if layout.count() == 0 {
        draw_text(
            frame,
            covered,
            zoom,
            Text {
                content: "connect a frame".to_string(),
                position: Point::new(bar.x + bar.width / 2.0, bar.y + bar.height / 2.0),
                color: DIM_TEXT_COLOR,
                size: 12.0,
                horizontal_alignment: alignment::Horizontal::Center,
                vertical_alignment: alignment::Vertical::Center,
                ..Text::default()
            },
        );
        return;
    }

    for (region, &slot) in layout.slots().iter().enumerate() {
        let rect = layout.region_rect(region);
        let color = FRAME_COLORS[slot.min(FRAME_COLORS.len() - 1)];
        let is_lit = lit == Some(slot);
        frame.fill(
            &Path::rectangle(Point::new(rect.x, rect.y), rect.size()),
            Color {
                a: if is_lit { 1.0 } else { 0.78 },
                ..color
            },
        );
        if is_lit {
            frame.stroke(
                &Path::rectangle(Point::new(rect.x, rect.y), rect.size()),
                Stroke::default().with_color(TEXT_COLOR).with_width(2.0),
            );
        }
        if rect.width >= 14.0 {
            draw_text(
                frame,
                covered,
                zoom,
                Text {
                    content: (slot + 1).to_string(),
                    position: Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0),
                    color: RAMP_TEXT_COLOR,
                    size: 12.0,
                    horizontal_alignment: alignment::Horizontal::Center,
                    vertical_alignment: alignment::Vertical::Center,
                    ..Text::default()
                },
            );
        }
    }

    // The blend zones sit over the regions as a faint lighter band.
    for &(start, end) in layout.ramp.zones().iter().take(layout.count() - 1) {
        if end > start {
            frame.fill(
                &Path::rectangle(
                    Point::new(bar.x + start * bar.width, bar.y),
                    nih_plug_iced::Size::new((end - start) * bar.width, bar.height),
                ),
                Color {
                    a: 0.25,
                    ..TEXT_COLOR
                },
            );
        }
    }

    for boundary in 0..layout.count() - 1 {
        let held = graph.interaction
            == Interaction::RampHandle {
                node: index,
                boundary,
            };
        let rect = layout.handle_rect(boundary);
        frame.fill(
            &rounded_rect(rect, 2.0),
            if held {
                TEXT_COLOR
            } else {
                Color::from_rgb(0.88, 0.89, 0.93)
            },
        );
    }

    // Position: a dot above the bar, at the live value, with a thin line down to the bar.
    let live = live_knobs(graph, index, &levels);
    let x = layout.position_x(super::ramp::live_position(&live));
    let tip = bar.y - 2.0;
    frame.stroke(
        &Path::line(Point::new(x, tip), Point::new(x, bar.y + bar.height)),
        Stroke::default()
            .with_color(Color {
                a: 0.8,
                ..CONTROL_COLOR
            })
            .with_width(1.0),
    );
    frame.fill(
        &Path::new(|builder| {
            builder.move_to(Point::new(x - 4.0, tip - 7.0));
            builder.line_to(Point::new(x + 4.0, tip - 7.0));
            builder.line_to(Point::new(x, tip));
            builder.close();
        }),
        CONTROL_COLOR,
    );

    // A region the cursor is over lights its pin with a ring.
    if let Some(slot) = lit {
        if let Some(pin) = node.input_point(Port::Frame(slot)) {
            frame.stroke(
                &Path::circle(pin, PIN_RADIUS + 5.0),
                Stroke::default()
                    .with_color(FRAME_COLORS[slot.min(FRAME_COLORS.len() - 1)])
                    .with_width(2.0),
            );
        }
    }
}

/// The cubic Bézier segments of a smooth curve through `points`, as (first control, second control,
/// end) for each step after the first point. It is a Catmull-Rom spline, so the curve passes
/// through every point with no kink. A control point stays between `top` and `bottom`, so a sharp
/// peak does not swing the curve out of the box.
pub(super) fn smooth_segments(
    points: &[Point],
    top: f32,
    bottom: f32,
) -> Vec<(Point, Point, Point)> {
    let at = |i: isize| points[i.clamp(0, points.len() as isize - 1) as usize];
    let keep = |p: Point| Point::new(p.x, p.y.clamp(top, bottom));
    (0..points.len().saturating_sub(1) as isize)
        .map(|i| {
            let (before, start, end, after) = (at(i - 1), at(i), at(i + 1), at(i + 2));
            let c1 = Point::new(
                start.x + (end.x - before.x) / 6.0,
                start.y + (end.y - before.y) / 6.0,
            );
            let c2 = Point::new(
                end.x - (after.x - start.x) / 6.0,
                end.y - (after.y - start.y) / 6.0,
            );
            (keep(c1), keep(c2), end)
        })
        .collect()
}

/// The EQ node's graph: a grid, the combined response of the four bands, and a numbered point for
/// each band. The numbers match the Q knobs. Each band's toggle is drawn beside its Q knob.
pub(super) fn draw_eq(
    frame: &mut Frame,
    index: usize,
    graph: &Graph,
    levels: ControlLevels,
    covered: &[Rectangle],
    zoom: f32,
) {
    let node = &graph.nodes[index];
    let live = live_knobs(graph, index, &levels);
    let (Some(bounds), Some(handles)) = (node.eq_bounds(), eq_handles(node, &live)) else {
        return;
    };
    frame.fill(
        &rounded_rect(bounds, DROPDOWN_CORNER_RADIUS),
        DROPDOWN_COLOR,
    );

    let faint = |alpha: f32| {
        Stroke::default()
            .with_color(Color {
                a: alpha,
                ..TEXT_COLOR
            })
            .with_width(1.0)
    };
    // Lines at each decade of frequency, and a brighter one at 0 dB.
    for freq in [100.0, 1000.0, 10000.0] {
        let x = bounds.x + eq::position_of(freq) * bounds.width;
        frame.stroke(
            &Path::line(
                Point::new(x, bounds.y),
                Point::new(x, bounds.y + bounds.height),
            ),
            faint(0.08),
        );
    }
    let mid = bounds.y + bounds.height / 2.0;
    frame.stroke(
        &Path::line(
            Point::new(bounds.x, mid),
            Point::new(bounds.x + bounds.width, mid),
        ),
        faint(0.2),
    );

    // The analyzer's spectrum sits behind the curve, as a filled shape on the same axes. Each band
    // is one point, at its middle on the log axis, and its level maps from the floor to 0 dB.
    if let Some(bins) = graph.eq_spectrum(index) {
        let at = |i: usize, db: f32| {
            let x = (i as f32 + 0.5) / BINS as f32;
            let y = ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0);
            Point::new(
                bounds.x + x * bounds.width,
                bounds.y + (1.0 - y) * bounds.height,
            )
        };
        let bottom = bounds.y + bounds.height;
        let points: Vec<Point> = bins.iter().enumerate().map(|(i, db)| at(i, *db)).collect();
        let area = Path::new(|builder| {
            builder.move_to(Point::new(points[0].x, bottom));
            builder.line_to(points[0]);
            // A smooth curve through the points, so the bands do not read as straight facets.
            for (c1, c2, end) in smooth_segments(&points, bounds.y, bottom) {
                builder.bezier_curve_to(c1, c2, end);
            }
            builder.line_to(Point::new(points[BINS - 1].x, bottom));
            builder.close();
        });
        frame.fill(&area, ANALYZER_COLOR);
    }

    // The response reads Q through the live values, so a wire that drives a Q moves the curve.
    let params = eq::params(node, &live);
    let samples = bounds.width as usize;
    let curve = Path::new(|builder| {
        for i in 0..=samples {
            let x = i as f32 / samples as f32;
            let db = crate::dsp::effects::eq::response_db(
                &params,
                eq::frequency_at(x),
                eq::VIEW_SAMPLE_RATE,
            );
            let point = Point::new(
                bounds.x + x * bounds.width,
                bounds.y + (1.0 - eq::height_of(db)) * bounds.height,
            );
            if i == 0 {
                builder.move_to(point);
            } else {
                builder.line_to(point);
            }
        }
    });
    frame.stroke(
        &curve,
        Stroke::default()
            .with_color(TEXT_COLOR)
            .with_width(1.5)
            .with_line_cap(LineCap::Round),
    );

    for (band, handle) in handles.iter().enumerate() {
        let held = graph.interaction == Interaction::EqPoint { node: index, band };
        frame.fill(
            &Path::circle(*handle, if held { 5.5 } else { 4.5 }),
            TEXT_COLOR,
        );
        draw_text(
            frame,
            covered,
            zoom,
            Text {
                content: (band + 1).to_string(),
                position: Point::new(handle.x, (handle.y - 11.0).max(bounds.y + 6.0)),
                color: DIM_TEXT_COLOR,
                size: 10.0,
                horizontal_alignment: alignment::Horizontal::Center,
                vertical_alignment: alignment::Vertical::Center,
                ..Text::default()
            },
        );
    }

    // Each toggle is a button with a small picture of what its band does now.
    for (band, toggle) in node.eq_toggles() {
        frame.fill(
            &rounded_rect(toggle, DROPDOWN_CORNER_RADIUS),
            DROPDOWN_COLOR,
        );
        let art = Rectangle {
            x: toggle.x + 7.0,
            y: toggle.y + 5.0,
            width: toggle.width - 14.0,
            height: toggle.height - 10.0,
        };
        let icon = Path::new(|builder| {
            for (i, (x, y)) in eq::toggle_icon(node, band).into_iter().enumerate() {
                let point = Point::new(art.x + x * art.width, art.y + y * art.height);
                if i == 0 {
                    builder.move_to(point);
                } else {
                    builder.line_to(point);
                }
            }
        });
        frame.stroke(
            &icon,
            Stroke::default()
                .with_color(TEXT_COLOR)
                .with_width(1.5)
                .with_line_cap(LineCap::Round),
        );
    }
}

/// The box for typing a knob's value: the text with a caret, over the knob. The text is on a
/// lighter ground while it is still selected, so it reads as the thing the next key replaces.
pub(super) fn draw_knob_entry(frame: &mut Frame, entry: &KnobEntry, rect: Rectangle, zoom: f32) {
    draw_shadow(frame, rect, DROPDOWN_CORNER_RADIUS, FLOAT_SHADOW);
    frame.fill(&rounded_rect(rect, DROPDOWN_CORNER_RADIUS), DROPDOWN_COLOR);
    frame.stroke(
        &rounded_rect(rect, DROPDOWN_CORNER_RADIUS),
        Stroke::default()
            .with_color(SELECTION_COLOR)
            .with_width(1.0),
    );
    let content = if entry.fresh {
        entry.text.clone()
    } else {
        format!("{}|", entry.text)
    };
    if entry.fresh {
        // A selection band behind the text.
        let width = (entry.text.chars().count() as f32 * 7.0 + 8.0).min(rect.width - 8.0);
        let band = Rectangle {
            x: rect.x + (rect.width - width) / 2.0,
            y: rect.y + 3.0,
            width,
            height: rect.height - 6.0,
        };
        frame.fill(
            &rounded_rect(band, 3.0),
            Color {
                a: 0.45,
                ..SELECTION_COLOR
            },
        );
    }
    draw_text(
        frame,
        &[],
        zoom,
        Text {
            content,
            position: Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0),
            color: TEXT_COLOR,
            size: 13.0,
            horizontal_alignment: alignment::Horizontal::Center,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        },
    );
}

/// A switch: a box with a check when on, and its label. The output's "Always" is dimmed while
/// mono is off, since it has no effect then.
pub(super) fn draw_switch(
    frame: &mut Frame,
    node: &FlodeNode,
    index: usize,
    label: &str,
    covered: &[Rectangle],
    zoom: f32,
) {
    let row = node.switch_bounds(index);
    let enabled = index == 0 || node.switch(0);
    let text_color = if enabled { TEXT_COLOR } else { DIM_TEXT_COLOR };
    let box_x = row.x + 2.0;
    let box_y = row.y + (row.height - CHECKBOX_SIZE) / 2.0;
    let outline = Rectangle {
        x: box_x,
        y: box_y,
        width: CHECKBOX_SIZE,
        height: CHECKBOX_SIZE,
    };
    frame.fill(&rounded_rect(outline, 2.0), DROPDOWN_COLOR);
    if node.switch(index) {
        frame.fill(
            &rounded_rect(
                Rectangle {
                    x: box_x + 3.0,
                    y: box_y + 3.0,
                    width: CHECKBOX_SIZE - 6.0,
                    height: CHECKBOX_SIZE - 6.0,
                },
                1.0,
            ),
            CHECKBOX_CHECKED_COLOR,
        );
    }
    draw_text(
        frame,
        covered,
        zoom,
        Text {
            content: label.to_string(),
            position: Point::new(box_x + CHECKBOX_SIZE + 8.0, row.y + row.height / 2.0),
            color: text_color,
            size: 13.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        },
    );
}

/// The closed dropdown: the current label and a chevron. `dim` draws the label dimmed, for a value
/// that can't take effect.
pub(super) fn draw_dropdown(
    frame: &mut Frame,
    bounds: Rectangle,
    name: &str,
    label: &str,
    hovered: bool,
    dim: bool,
    zoom: f32,
    covered: &[Rectangle],
) {
    let color = if hovered {
        DROPDOWN_HOVER_COLOR
    } else {
        DROPDOWN_COLOR
    };
    frame.fill(&rounded_rect(bounds, DROPDOWN_CORNER_RADIUS), color);
    // The labels go through `draw_text`, so an open list over this node hides them. The name sits
    // dimmed on the left, and the chosen value sits right of centre, before the chevron.
    draw_text(
        frame,
        covered,
        zoom,
        Text {
            content: name.to_string(),
            position: Point::new(bounds.x + 8.0, bounds.y + bounds.height / 2.0),
            color: DIM_TEXT_COLOR,
            size: 11.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        },
    );
    draw_text(
        frame,
        covered,
        zoom,
        Text {
            content: label.to_string(),
            position: Point::new(
                bounds.x + bounds.width - 22.0,
                bounds.y + bounds.height / 2.0,
            ),
            color: if dim { DIM_TEXT_COLOR } else { TEXT_COLOR },
            size: 13.0,
            horizontal_alignment: alignment::Horizontal::Right,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        },
    );

    let chevron_x = bounds.x + bounds.width - 12.0;
    let chevron_y = bounds.y + bounds.height / 2.0;
    let chevron = Path::new(|builder| {
        builder.move_to(Point::new(chevron_x - 4.0, chevron_y - 2.0));
        builder.line_to(Point::new(chevron_x, chevron_y + 2.0));
        builder.line_to(Point::new(chevron_x + 4.0, chevron_y - 2.0));
    });
    frame.stroke(
        &chevron,
        Stroke::default()
            .with_color(TEXT_COLOR)
            .with_width(1.5)
            .with_line_cap(LineCap::Round),
    );
}

/// The open dropdown list. The selected row is highlighted. A row `disabled` marks is dimmed.
pub(super) fn draw_list(
    frame: &mut Frame,
    list: Rectangle,
    labels: &[&str],
    selected: usize,
    hovered_row: Option<usize>,
    disabled: &[bool],
    zoom: f32,
) {
    draw_shadow(frame, list, MENU_CORNER_RADIUS, FLOAT_SHADOW);
    frame.fill(&rounded_rect(list, MENU_CORNER_RADIUS), MENU_COLOR);

    for (row, label) in labels.iter().enumerate() {
        let row_y = list.y + row as f32 * WAVEFORM_ITEM_HEIGHT;
        if hovered_row == Some(row) {
            frame.fill(
                &rounded_rect(
                    Rectangle {
                        x: list.x + 4.0,
                        y: row_y + 2.0,
                        width: list.width - 8.0,
                        height: WAVEFORM_ITEM_HEIGHT - 4.0,
                    },
                    4.0,
                ),
                LIST_ROW_HOVER_COLOR,
            );
        }
        if row == selected {
            frame.fill(
                &rounded_rect(
                    Rectangle {
                        x: list.x + 4.0,
                        y: row_y + 2.0,
                        width: list.width - 8.0,
                        height: WAVEFORM_ITEM_HEIGHT - 4.0,
                    },
                    4.0,
                ),
                NODE_HEADER_COLOR,
            );
        }
        frame.fill_text(Text {
            content: label.to_string(),
            position: Point::new(list.x + 12.0, row_y + WAVEFORM_ITEM_HEIGHT / 2.0),
            color: if disabled.get(row).copied().unwrap_or(false) {
                DIM_TEXT_COLOR
            } else {
                TEXT_COLOR
            },
            size: 13.0 * zoom,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        });
    }
}

/// A white outline just outside the selected node.
pub(super) fn draw_selection(frame: &mut Frame, node: &FlodeNode) {
    let bounds = node.bounds();
    let outline = Rectangle {
        x: bounds.x - SELECTION_WIDTH,
        y: bounds.y - SELECTION_WIDTH,
        width: bounds.width + 2.0 * SELECTION_WIDTH,
        height: bounds.height + 2.0 * SELECTION_WIDTH,
    };
    // A soft glow in the accent color, widest and faintest first, then the outline itself.
    let outline_path = rounded_rect(outline, CORNER_RADIUS + SELECTION_WIDTH);
    for (extra, alpha) in SELECTION_GLOW {
        frame.stroke(
            &outline_path,
            Stroke::default()
                .with_color(Color {
                    a: alpha,
                    ..SELECTION_COLOR
                })
                .with_width(SELECTION_WIDTH + extra),
        );
    }
    frame.stroke(
        &outline_path,
        Stroke::default()
            .with_color(SELECTION_COLOR)
            .with_width(SELECTION_WIDTH),
    );
}

/// The box a drag over empty canvas selects with: a faint fill and a thin outline in the accent
/// color.
fn draw_selection_box(frame: &mut Frame, a: Point, b: Point) {
    let area = Rectangle {
        x: a.x.min(b.x),
        y: a.y.min(b.y),
        width: (a.x - b.x).abs(),
        height: (a.y - b.y).abs(),
    };
    let path = Path::rectangle(
        Point::new(area.x, area.y),
        nih_plug_iced::Size::new(area.width, area.height),
    );
    frame.fill(
        &path,
        Color {
            a: 0.08,
            ..SELECTION_COLOR
        },
    );
    frame.stroke(
        &path,
        Stroke::default()
            .with_color(Color {
                a: 0.6,
                ..SELECTION_COLOR
            })
            .with_width(1.0),
    );
}

/// The glow around the selected node: how much wider than the outline each layer is, and its
/// opacity.
const SELECTION_GLOW: [(f32, f32); 3] = [(9.0, 0.04), (5.5, 0.07), (2.5, 0.12)];

/// The burger button at the top left of the editor, beside the logo: a small square with three
/// short lines, in the same stroke style the logo draws its wires with. It lights while the
/// cursor is over it or its menu is open.
pub(super) fn draw_burger(frame: &mut Frame, hovered: bool, open: bool) {
    let burger = burger_bounds();
    draw_shadow(frame, burger, DROPDOWN_CORNER_RADIUS, FLOAT_SHADOW);
    let fill = if open {
        DROPDOWN_HOVER_COLOR
    } else if hovered {
        LIST_ROW_HOVER_COLOR
    } else {
        PILL_COLOR
    };
    frame.fill(&rounded_rect(burger, DROPDOWN_CORNER_RADIUS), fill);

    let inset = 9.0;
    let left = burger.x + inset;
    let right = burger.x + burger.width - inset;
    let gap = (burger.height - 2.0 * inset) / 2.0;
    for line in 0..3 {
        let y = burger.y + inset + line as f32 * gap;
        frame.stroke(
            &Path::line(Point::new(left, y), Point::new(right, y)),
            Stroke::default()
                .with_color(TEXT_COLOR)
                .with_width(2.0)
                .with_line_cap(LineCap::Round),
        );
    }
}

/// The burger menu's top-level list: Add Oscillator, then a row for each category, a divider,
/// then Presets and Groups. A row that opens something gets a submenu arrow, Add Oscillator does
/// not, since it places a node directly.
pub(super) fn draw_burger_menu(frame: &mut Frame, graph: &Graph) {
    let list = burger_list_bounds();
    draw_shadow(frame, list, MENU_CORNER_RADIUS, FLOAT_SHADOW);
    frame.fill(&rounded_rect(list, MENU_CORNER_RADIUS), MENU_COLOR);

    let hovered = graph
        .cursor_in
        .then(|| burger_row_at(graph.last_screen))
        .flatten();
    // A category, the preset list, or the group list being open lights its own row, the same way
    // a category's own submenu lights the preset list's row while it is open.
    let open_row = match (graph.category_menu, &graph.preset_list, &graph.group_list) {
        (Some(category), _, _) => Some(BurgerRow::Category(category)),
        (None, Some(_), _) => Some(BurgerRow::Presets),
        (None, None, Some(_)) => Some(BurgerRow::Groups),
        (None, None, None) => None,
    };

    for (index, row) in BURGER_ROWS.iter().enumerate() {
        let rect = burger_row_bounds(index);
        if hovered == Some(*row) || open_row == Some(*row) {
            light_rect(frame, rect);
        }
        let label = match row {
            BurgerRow::AddOscillator => format!("Add {}", NodeKind::Oscillator.title()),
            BurgerRow::AddSampler => format!("Add {}", NodeKind::Sampler.title()),
            BurgerRow::Category(category) => category.label().to_string(),
            // The row names the current preset, cut short to fit.
            BurgerRow::Presets => graph
                .preset_name
                .as_deref()
                .map_or("Presets".to_string(), shorten),
            BurgerRow::Groups => "Groups".to_string(),
        };
        rect_text(frame, rect, label, TEXT_COLOR);
        if !matches!(row, BurgerRow::AddOscillator | BurgerRow::AddSampler) {
            draw_submenu_arrow_rect(frame, rect);
        }
    }

    // The divider between Utility and Presets.
    let y = burger_row_bounds(BURGER_PRESETS_ROW).y - BURGER_DIVIDER_HEIGHT / 2.0;
    frame.stroke(
        &Path::line(
            Point::new(list.x + 10.0, y),
            Point::new(list.x + list.width - 10.0, y),
        ),
        Stroke::default()
            .with_color(PILL_DIVIDER_COLOR)
            .with_width(1.0),
    );
}

/// Lights a row's rectangle, the way a hovered row of a dropdown is lit.
fn light_rect(frame: &mut Frame, rect: Rectangle) {
    let lit = Rectangle {
        x: rect.x + 4.0,
        y: rect.y,
        width: rect.width - 8.0,
        height: rect.height,
    };
    frame.fill(
        &rounded_rect(lit, DROPDOWN_CORNER_RADIUS),
        LIST_ROW_HOVER_COLOR,
    );
}

/// Lights row `row` of a list that starts at `list`, each row `MENU_ITEM_HEIGHT` tall.
fn light_row(frame: &mut Frame, list: Rectangle, row: usize) {
    light_rect(
        frame,
        Rectangle {
            x: list.x,
            y: list.y + row as f32 * MENU_ITEM_HEIGHT,
            width: list.width,
            height: MENU_ITEM_HEIGHT,
        },
    );
}

/// The text of a row's rectangle.
fn rect_text(frame: &mut Frame, rect: Rectangle, content: String, color: Color) {
    frame.fill_text(Text {
        content,
        position: Point::new(rect.x + 12.0, rect.y + rect.height / 2.0),
        color,
        size: 13.0,
        vertical_alignment: alignment::Vertical::Center,
        ..Text::default()
    });
}

/// The text of one row of a list that starts at `list`, each row `MENU_ITEM_HEIGHT` tall.
fn list_row_text(frame: &mut Frame, list: Rectangle, row: usize, content: String, color: Color) {
    rect_text(
        frame,
        Rectangle {
            x: list.x,
            y: list.y + row as f32 * MENU_ITEM_HEIGHT,
            width: list.width,
            height: MENU_ITEM_HEIGHT,
        },
        content,
        color,
    );
}

/// A small arrow pointing right, at the right end of a row's rectangle. Marks a row that opens a
/// submenu.
fn draw_submenu_arrow_rect(frame: &mut Frame, rect: Rectangle) {
    let x = rect.x + rect.width - 16.0;
    let y = rect.y + rect.height / 2.0;
    let arrow = Path::new(|builder| {
        builder.move_to(Point::new(x - 2.0, y - 4.0));
        builder.line_to(Point::new(x + 2.0, y));
        builder.line_to(Point::new(x - 2.0, y + 4.0));
    });
    frame.stroke(
        &arrow,
        Stroke::default()
            .with_color(TEXT_COLOR)
            .with_width(1.5)
            .with_line_cap(LineCap::Round),
    );
}

/// A small arrow pointing right, at the right end of row `row` of a list that starts at `list`.
fn draw_submenu_arrow(frame: &mut Frame, list: Rectangle, row: usize) {
    draw_submenu_arrow_rect(
        frame,
        Rectangle {
            x: list.x,
            y: list.y + row as f32 * MENU_ITEM_HEIGHT,
            width: list.width,
            height: MENU_ITEM_HEIGHT,
        },
    );
}

/// The list under the Presets row: "Save as...", the categories, then the presets with none.
/// A category with its submenu open is highlighted, and the submenu is drawn beside it. The
/// current preset is marked. An empty library says so.
pub(super) fn draw_preset_list(frame: &mut Frame, bounds: Rectangle, graph: &Graph) {
    let Some(menu) = &graph.preset_list else {
        return;
    };
    let library = &menu.library;
    let list = preset_list_bounds(bounds, library);
    draw_shadow(frame, list, MENU_CORNER_RADIUS, FLOAT_SHADOW);
    frame.fill(&rounded_rect(list, MENU_CORNER_RADIUS), MENU_COLOR);
    let (categories, loose) = preset_rows_shown(bounds, library);

    // The row under the cursor lights. A row of the open submenu is lit by the submenu's own draw.
    if graph.cursor_in {
        let row = preset_row_at(bounds, menu, graph.last_screen)
            .and_then(|row| row.list_line(categories));
        if let Some(row) = row {
            light_row(frame, list, row);
        }
    }

    list_row_text(frame, list, 0, "Save as...".to_string(), TEXT_COLOR);
    list_row_text(frame, list, 1, "Init".to_string(), TEXT_COLOR);
    if library.is_empty() {
        list_row_text(
            frame,
            list,
            PRESET_ACTION_ROWS,
            "No presets yet".to_string(),
            DIM_TEXT_COLOR,
        );
    }
    for (index, category) in library.categories.iter().take(categories).enumerate() {
        let row_number = PRESET_ACTION_ROWS + index;
        if menu.open == Some(index) {
            let row = Rectangle {
                x: list.x + 4.0,
                y: list.y + row_number as f32 * MENU_ITEM_HEIGHT,
                width: list.width - 8.0,
                height: MENU_ITEM_HEIGHT,
            };
            frame.fill(
                &rounded_rect(row, DROPDOWN_CORNER_RADIUS),
                LIST_ROW_HOVER_COLOR,
            );
        }
        // A category holding the current preset says so, so it is easy to find again.
        let holds_current = graph.preset_category == category.name;
        let content = if holds_current && graph.preset_name.is_some() {
            format!("{}  *", category.name)
        } else {
            category.name.clone()
        };
        list_row_text(frame, list, row_number, content, TEXT_COLOR);
        draw_submenu_arrow(frame, list, row_number);
    }
    for (index, name) in library.loose.iter().take(loose).enumerate() {
        let current =
            graph.preset_name.as_deref() == Some(name.as_str()) && graph.preset_category.is_empty();
        let content = if current {
            format!("{name}  (current)")
        } else {
            name.clone()
        };
        let row_number = PRESET_ACTION_ROWS + categories + index;
        list_row_text(frame, list, row_number, content, TEXT_COLOR);
    }
    let hidden = (library.categories.len() - categories) + (library.loose.len() - loose);
    if hidden > 0 {
        // Only the first rows fit above the keys.
        frame.fill_text(Text {
            content: format!("{hidden} more not shown"),
            position: Point::new(list.x + 12.0, list.y + list.height + 10.0),
            color: DIM_TEXT_COLOR,
            size: 11.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        });
    }

    if let Some(open) = menu.open {
        draw_submenu(frame, bounds, graph, open);
    }
}

/// The list under the Groups row, one row per saved group, with a note under it if the rows
/// that fit above the keys are not all of them. An empty folder says so.
pub(super) fn draw_group_list(frame: &mut Frame, bounds: Rectangle, graph: &Graph) {
    let Some(entries) = &graph.group_list else {
        return;
    };
    let list = group_list_bounds(bounds, entries.len());
    draw_shadow(frame, list, MENU_CORNER_RADIUS, FLOAT_SHADOW);
    frame.fill(&rounded_rect(list, MENU_CORNER_RADIUS), MENU_COLOR);
    if graph.cursor_in {
        if let Some(row) = group_row_at(bounds, entries.len(), graph.last_screen) {
            light_row(frame, list, row);
        }
    }
    let shown = group_rows_shown(bounds, entries.len());
    if entries.is_empty() {
        list_row_text(
            frame,
            list,
            0,
            "No saved groups".to_string(),
            DIM_TEXT_COLOR,
        );
    }
    for (row, entry) in entries.iter().take(shown).enumerate() {
        list_row_text(frame, list, row, entry.label(), TEXT_COLOR);
    }
    if entries.len() > shown {
        frame.fill_text(Text {
            content: format!("{} more not shown", entries.len() - shown),
            position: Point::new(list.x + 12.0, list.y + list.height + 10.0),
            color: DIM_TEXT_COLOR,
            size: 11.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        });
    }
}

/// The submenu of the category at position `open`: its presets, with the current one marked.
fn draw_submenu(frame: &mut Frame, bounds: Rectangle, graph: &Graph, open: usize) {
    let Some(menu) = &graph.preset_list else {
        return;
    };
    let Some(category) = menu.library.categories.get(open) else {
        return;
    };
    let sub = submenu_bounds(bounds, &menu.library, open);
    draw_shadow(frame, sub, MENU_CORNER_RADIUS, FLOAT_SHADOW);
    frame.fill(&rounded_rect(sub, MENU_CORNER_RADIUS), MENU_COLOR);
    if graph.cursor_in {
        if let Some(PresetRow::Sub(_, row)) = preset_row_at(bounds, menu, graph.last_screen) {
            light_row(frame, sub, row);
        }
    }
    let shown = submenu_rows_shown(bounds, &menu.library, open);
    for (index, name) in category.presets.iter().take(shown).enumerate() {
        let current = graph.preset_name.as_deref() == Some(name.as_str())
            && graph.preset_category == category.name;
        let content = if current {
            format!("{name}  (current)")
        } else {
            name.clone()
        };
        list_row_text(frame, sub, index, content, TEXT_COLOR);
    }
    if category.presets.len() > shown {
        let more = category.presets.len() - shown;
        frame.fill_text(Text {
            content: format!("{more} more not shown"),
            position: Point::new(sub.x + 12.0, sub.y + sub.height + 10.0),
            color: DIM_TEXT_COLOR,
            size: 11.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        });
    }
}

/// The line under the burger button that says what a save or load did, for a few seconds.
pub(super) fn draw_status(frame: &mut Frame, _bounds: Rectangle, graph: &Graph) {
    let Some((text, since)) = &graph.status else {
        return;
    };
    if since.elapsed() > STATUS_SECONDS {
        return;
    }
    let burger = burger_bounds();
    frame.fill_text(Text {
        content: text.clone(),
        position: Point::new(burger.x, burger.y + burger.height + 16.0),
        color: DIM_TEXT_COLOR,
        size: 12.0,
        horizontal_alignment: alignment::Horizontal::Left,
        vertical_alignment: alignment::Vertical::Center,
        ..Text::default()
    });
}

/// How big the mode badge is, and the gap it keeps from the strip above it and the editor's edge.
const MODE_BADGE_SIZE: (f32, f32) = (78.0, 22.0);
const MODE_BADGE_MARGIN: f32 = 10.0;

/// The mode badge's rectangle, anchored to the bottom right of the editor, just above the key
/// strip. `bounds` is the editor's.
pub(super) fn mode_badge_bounds(bounds: Rectangle) -> Rectangle {
    let (width, height) = MODE_BADGE_SIZE;
    let strip = piano::strip_bounds(bounds);
    Rectangle {
        x: bounds.width - MODE_BADGE_MARGIN - width,
        y: strip.y - MODE_BADGE_MARGIN - height,
        width,
        height,
    }
}

/// Draws the small pill that says which mode the keyboard is in. It is a legend, not a button:
/// Tab is the only way to switch, so the badge does not need a hit test of its own.
fn draw_mode_badge(frame: &mut Frame, bounds: Rectangle, mode: EditorMode) {
    let badge = mode_badge_bounds(bounds);
    draw_shadow(frame, badge, badge.height / 2.0, FLOAT_SHADOW);
    let (fill, text) = match mode {
        EditorMode::Keyboard => (PILL_COLOR, DIM_TEXT_COLOR),
        EditorMode::Edit => (SELECTION_COLOR, BACKGROUND_COLOR),
    };
    frame.fill(&rounded_rect(badge, badge.height / 2.0), fill);
    frame.fill_text(Text {
        content: mode.label().to_string(),
        position: Point::new(badge.x + badge.width / 2.0, badge.y + badge.height / 2.0),
        color: text,
        size: 12.0,
        horizontal_alignment: alignment::Horizontal::Center,
        vertical_alignment: alignment::Vertical::Center,
        ..Text::default()
    });
}

/// The list under an open category. Its rows are the category's node kinds, or a note when the
/// category has none yet.
pub(super) fn draw_category_list(
    frame: &mut Frame,
    bounds: Rectangle,
    category: Category,
    graph: &Graph,
) {
    let list = category_list_bounds(bounds, category);
    draw_shadow(frame, list, MENU_CORNER_RADIUS, FLOAT_SHADOW);
    frame.fill(&rounded_rect(list, MENU_CORNER_RADIUS), MENU_COLOR);
    // A row lights under the cursor, unless it is a kind the graph cannot take another of.
    if graph.cursor_in {
        let hovered = category_row_at(bounds, category, graph.last_screen)
            .filter(|&kind| graph.can_add(kind))
            .and_then(|kind| category.kinds().iter().position(|&k| k == kind));
        if let Some(row) = hovered {
            light_row(frame, list, row);
        }
    }

    let labels: Vec<&str> = if category.kinds().is_empty() {
        vec!["Empty for now"]
    } else {
        category.kinds().iter().map(|kind| kind.title()).collect()
    };
    for (row, label) in labels.iter().enumerate() {
        // A kind that is one per graph is dimmed while the graph has one.
        let available = category
            .kinds()
            .get(row)
            .is_none_or(|&kind| graph.can_add(kind));
        frame.fill_text(Text {
            content: label.to_string(),
            position: Point::new(
                list.x + 12.0,
                list.y + row as f32 * MENU_ITEM_HEIGHT + MENU_ITEM_HEIGHT / 2.0,
            ),
            color: if category.kinds().is_empty() || !available {
                DIM_TEXT_COLOR
            } else {
                TEXT_COLOR
            },
            size: 13.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        });
    }
}

/// The right-click menu: one row for each entry the node's kind offers.
pub(super) fn draw_menu(
    frame: &mut Frame,
    menu: ContextMenu,
    node: &FlodeNode,
    hovered_row: Option<usize>,
) {
    let bounds = menu_bounds(menu);
    draw_shadow(frame, bounds, MENU_CORNER_RADIUS, FLOAT_SHADOW);
    frame.fill(&rounded_rect(bounds, MENU_CORNER_RADIUS), MENU_COLOR);
    if let Some(row) = hovered_row {
        light_row(frame, bounds, row);
    }
    for (row, item) in menu.items.iter().enumerate() {
        frame.fill_text(Text {
            content: item.label(node).to_string(),
            position: Point::new(
                bounds.x + 12.0,
                bounds.y + row as f32 * MENU_ITEM_HEIGHT + MENU_ITEM_HEIGHT / 2.0,
            ),
            color: TEXT_COLOR,
            size: 14.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        });
    }
}

/// The drop chooser: a line naming what was dropped, and under it a card for each kind of node the
/// files can become, side by side. The card under the cursor is lit. Each card has a small picture
/// of what it makes: a stack of waves in the table color for a wavetable, a burst of sound in the
/// audio color for a sampler.
fn draw_drop_choice(frame: &mut Frame, bounds: Rectangle, graph: &Graph) {
    let Some(choice) = &graph.drop_choice else {
        return;
    };
    let area = drop_choice_bounds(bounds, choice.screen);
    draw_shadow(frame, area, MENU_CORNER_RADIUS, FLOAT_SHADOW);
    frame.fill(&rounded_rect(area, MENU_CORNER_RADIUS), MENU_COLOR);

    let title = match choice.paths.as_slice() {
        [one] => {
            let name = one
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            format!("Drop {} as", shorten_to(&name, 28))
        }
        many => format!("Drop {} files as", many.len()),
    };
    frame.fill_text(Text {
        content: title,
        position: Point::new(
            area.x + DROP_PADDING + 6.0,
            area.y + DROP_TITLE_HEIGHT / 2.0,
        ),
        color: DIM_TEXT_COLOR,
        size: 12.0,
        vertical_alignment: alignment::Vertical::Center,
        ..Text::default()
    });

    let hovered = if graph.cursor_in {
        drop_option_at(area, graph.last_screen)
    } else {
        None
    };
    for option in DropOption::ALL {
        let card = drop_card_bounds(area, option);
        let fill = if hovered == Some(option) {
            LIST_ROW_HOVER_COLOR
        } else {
            DROPDOWN_COLOR
        };
        frame.fill(&rounded_rect(card, DROPDOWN_CORNER_RADIUS), fill);
        frame.fill_text(Text {
            content: option.label().to_string(),
            position: Point::new(card.x + 10.0, card.y + 22.0),
            color: TEXT_COLOR,
            size: 14.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: option.hint().to_string(),
            position: Point::new(card.x + 10.0, card.y + 44.0),
            color: DIM_TEXT_COLOR,
            size: 11.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        });
        let glyph = Rectangle {
            x: card.x + card.width - 40.0,
            y: card.y + 12.0,
            width: 30.0,
            height: 20.0,
        };
        match option {
            DropOption::Wavetable => draw_table_glyph(frame, glyph),
            DropOption::Sampler => draw_sample_glyph(frame, glyph),
        }
    }
}

/// `name` cut to at most `max` characters, with an ellipsis if it was longer.
fn shorten_to(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        return name.to_string();
    }
    let kept: String = name.chars().take(max.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// Three sine cycles, each a little higher and fainter than the last, like frames stacked into a
/// table.
fn draw_table_glyph(frame: &mut Frame, area: Rectangle) {
    const STEPS: usize = 24;
    for layer in 0..3 {
        let lift = layer as f32 * 4.0;
        let alpha = 1.0 - layer as f32 * 0.3;
        let amplitude = area.height * 0.3;
        let middle = area.y + area.height - amplitude - lift;
        let wave = Path::new(|builder| {
            for step in 0..=STEPS {
                let t = step as f32 / STEPS as f32;
                let x = area.x + layer as f32 * 3.0 + t * (area.width - 6.0);
                let y = middle - amplitude * (t * std::f32::consts::TAU).sin();
                if step == 0 {
                    builder.move_to(Point::new(x, y));
                } else {
                    builder.line_to(Point::new(x, y));
                }
            }
        });
        frame.stroke(
            &wave,
            Stroke::default()
                .with_color(Color {
                    a: alpha,
                    ..TABLE_COLOR
                })
                .with_width(1.4),
        );
    }
}

/// A row of bars that swell and die away, like a recorded sound's waveform.
fn draw_sample_glyph(frame: &mut Frame, area: Rectangle) {
    const HEIGHTS: [f32; 9] = [0.25, 0.6, 1.0, 0.8, 0.9, 0.55, 0.4, 0.25, 0.12];
    let middle = area.y + area.height / 2.0;
    let step = area.width / (HEIGHTS.len() - 1) as f32;
    let bars = Path::new(|builder| {
        for (i, height) in HEIGHTS.iter().enumerate() {
            let x = area.x + i as f32 * step;
            let half = height * area.height / 2.0;
            builder.move_to(Point::new(x, middle - half));
            builder.line_to(Point::new(x, middle + half));
        }
    });
    frame.stroke(
        &bars,
        Stroke::default()
            .with_color(WIRE_COLOR)
            .with_width(2.0)
            .with_line_cap(LineCap::Round),
    );
}

/// A rectangle with rounded corners of radius `r`. Each corner is a quadratic curve whose control
/// point is the sharp corner. Iced's arc builders produced skewed corners here.
pub(super) fn rounded_rect(bounds: Rectangle, r: f32) -> Path {
    let x0 = bounds.x;
    let y0 = bounds.y;
    let x1 = bounds.x + bounds.width;
    let y1 = bounds.y + bounds.height;
    Path::new(|builder| {
        builder.move_to(Point::new(x0 + r, y0));
        builder.line_to(Point::new(x1 - r, y0));
        builder.quadratic_curve_to(Point::new(x1, y0), Point::new(x1, y0 + r));
        builder.line_to(Point::new(x1, y1 - r));
        builder.quadratic_curve_to(Point::new(x1, y1), Point::new(x1 - r, y1));
        builder.line_to(Point::new(x0 + r, y1));
        builder.quadratic_curve_to(Point::new(x0, y1), Point::new(x0, y1 - r));
        builder.line_to(Point::new(x0, y0 + r));
        builder.quadratic_curve_to(Point::new(x0, y0), Point::new(x0 + r, y0));
        builder.close();
    })
}

/// The quick add box: a search field with the typed text and a caret, and under it a row for each
/// matching node. The lit row is the one Enter adds. With no match, one dim row says so.
pub(super) fn draw_quick_add(frame: &mut Frame, bounds: Rectangle, graph: &Graph) {
    let Some(open) = &graph.quick_add else {
        return;
    };
    let results = graph.quick_add_picks();
    let area = quick_add_bounds(bounds, open.screen, results.len());
    draw_shadow(frame, area, MENU_CORNER_RADIUS, FLOAT_SHADOW);
    frame.fill(&rounded_rect(area, MENU_CORNER_RADIUS), MENU_COLOR);

    let field = Rectangle {
        x: area.x + 6.0,
        y: area.y + 6.0,
        width: area.width - 12.0,
        height: QUICK_ADD_FIELD_HEIGHT - 12.0,
    };
    frame.fill(&rounded_rect(field, DROPDOWN_CORNER_RADIUS), DROPDOWN_COLOR);
    let (shown, shade) = if open.query.is_empty() {
        ("Search nodes and groups|".to_string(), DIM_TEXT_COLOR)
    } else {
        (format!("{}|", open.query), TEXT_COLOR)
    };
    let text = |frame: &mut Frame, content: String, y: f32, color: Color| {
        frame.fill_text(Text {
            content,
            position: Point::new(area.x + 14.0, y),
            color,
            size: 13.0,
            vertical_alignment: alignment::Vertical::Center,
            ..Text::default()
        });
    };
    text(frame, shown, field.y + field.height / 2.0, shade);

    let list = Rectangle {
        y: area.y + QUICK_ADD_FIELD_HEIGHT,
        height: area.height - QUICK_ADD_FIELD_HEIGHT,
        ..area
    };
    if results.is_empty() {
        text(
            frame,
            "No match".to_string(),
            list.y + MENU_ITEM_HEIGHT / 2.0,
            DIM_TEXT_COLOR,
        );
        return;
    }
    light_row(frame, list, open.selected.min(results.len() - 1));
    for (row, pick) in results.iter().enumerate() {
        let y = list.y + row as f32 * MENU_ITEM_HEIGHT + MENU_ITEM_HEIGHT / 2.0;
        match pick {
            QuickPick::Kind(kind) => text(frame, kind.title().to_string(), y, TEXT_COLOR),
            QuickPick::Group(index) => {
                let Some(group) = open.groups.get(*index) else {
                    continue;
                };
                text(frame, group.entry.name.clone(), y, TEXT_COLOR);
                // A dim tag on the right tells a saved group from a node kind.
                frame.fill_text(Text {
                    content: "Group".to_string(),
                    position: Point::new(area.x + area.width - 14.0, y),
                    color: DIM_TEXT_COLOR,
                    size: 11.0,
                    horizontal_alignment: alignment::Horizontal::Right,
                    vertical_alignment: alignment::Vertical::Center,
                    ..Text::default()
                });
            }
        }
    }
}
