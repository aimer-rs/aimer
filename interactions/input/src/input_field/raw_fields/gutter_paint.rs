use super::*;

// The margin of line numbers and the band behind the caret's line: how wide the margin is, and
// how both are painted.
//
// The margin is part of the field's left padding, so everything that places text, the caret, a
// click or a scroll by the padding is right without knowing the margin is there. The numbers are
// drawn as one block of text, a number on the first row of each line and an empty row for the rows
// a wrapped line goes on to, so that they are as far apart as the text's rows.

/// How wide a digit is, as a share of the font size. A monospace face is about 0.6 of it, and the
/// margin is made a little wider than that so a proportional face's widest digit fits too.
const DIGIT_ADVANCE: f32 = 0.62;

/// Where an icon of the margin was drawn, in logical pixels from the field's outer origin, and what
/// pressing it does.
#[derive(Clone)]
pub(crate) struct MarkerHit {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub on_press: Rc<dyn Fn()>,
}

impl RawTextField {
    /// The width of the column of icons before the numbers: none without them.
    fn marker_column_width(&self) -> f32 {
        self.gutter_markers.as_ref().map_or(0.0, |markers| markers.size)
    }

    /// The width of the margin of line numbers: none without line numbers.
    /// Rounded to whole device pixels so the text origin shares the same pixel phase as the
    /// field's outer edge and gutter numbers.
    pub(super) fn gutter_width(&self) -> f32 {
        let Some(numbers) = self.line_numbers else {
            return 0.0;
        };
        let digits = digits_of(self.controller.value().line_count()).max(numbers.min_digits);
        let digit = self.scaled_font_size(&self.text_style) * DIGIT_ADVANCE;
        aimer_widget::snap_to_device_pixel(
            (numbers.gap_before + numbers.gap_after) + digits as f32 * digit + self.marker_column_width(),
            self.device_scale.get(),
        )
    }

    /// Which line (counted from zero) the pointer is vertically over, using the row bands recorded
    /// the last time the margin was painted. `None` when the pointer is outside the field or no
    /// row band covers its vertical position.
    pub(super) fn hovered_gutter_line(&self) -> Option<usize> {
        let (pos, origin) = (self.pointer_pos.get()?, self.cached_bounds.get_bounds()?);
        let y = pos.y - origin.y;
        self.gutter_line_bands
            .borrow()
            .iter()
            .find(|&&(_, top, bottom)| y >= top && y < bottom)
            .map(|&(line, _, _)| line)
    }

    /// What pressing the point `pos` (window coordinates) does, if it is on an icon of the margin.
    pub(crate) fn gutter_marker_at(&self, pos: Vec2d) -> Option<Rc<dyn Fn()>> {
        let origin = self.cached_bounds.get_bounds()?;
        let (x, y) = (pos.x - origin.x, pos.y - origin.y);
        let icon = self
            .marker_hits
            .borrow()
            .iter()
            .find(|hit| x >= hit.x && x <= hit.x + hit.size && y >= hit.y && y <= hit.y + hit.size)
            .map(|hit| Rc::clone(&hit.on_press));
        // A button of a label after a line is pressed as an icon of the margin is: it is called with where it is.
        // So is a swatch after a number.
        icon.or_else(|| {
            [&self.label_hits, &self.swatch_hits]
                .into_iter()
                .find_map(|hits| {
                    hits.borrow()
                        .iter()
                        .find(|hit| x >= hit.x && x <= hit.x + hit.width && y >= hit.y && y <= hit.y + hit.height)
                        .cloned()
                })
                .map(|hit| {
                    let press = Rc::clone(&hit.on_press);
                    let spot = crate::input_field::line_labels::FieldSpot {
                        x: hit.x,
                        y: hit.y,
                        width: hit.width,
                        height: hit.height,
                        extent: Some((origin.width, origin.height)),
                    };
                    Rc::new(move || press(spot)) as Rc<dyn Fn()>
                })
        })
    }

    /// The left padding in logical pixels: the one asked for, and the margin of line numbers.
    #[inline]
    pub(super) fn padding_left_px(&self, width: f32) -> f32 {
        self.padding.left.resolve_inset(width) + self.gutter_width()
    }

    /// Fills the band behind the line the caret is on, from the left edge of the field to its right
    /// edge. Drawn before the margin and the text, so both are on top of it.
    pub(super) fn paint_current_line(&self, canvas: &Canvas, layout: &LocalFieldLayout) {
        let Some(color) = self.current_line else {
            return;
        };
        let Some(caret) = layout.geometry.caret_geometry(self.cursor.offset()) else {
            return;
        };
        // A caret in the lines an embedded widget stands in for is not in any row the user can see, so
        // there is no line to mark.
        // The caret's offset is of the whole text, and an embed's range is from the start of the window.
        let local = caret
            .offset
            .saturating_sub(layout.geometry.window.as_ref().map_or(0, |window| window.byte_base));
        if layout
            .geometry
            .embeds
            .iter()
            .any(|embed| embed.range.start <= local && local < embed.range.end.max(embed.range.start + 1))
        {
            return;
        }
        let top = layout.outline_top + layout.padding_top + layout.base_y + caret.y - layout.scroll_y;
        let height = line_box_height(caret.height, layout.line_height);
        let (view_top, clip_height) = self.clip_rows(layout);
        let view_bottom = view_top + clip_height;
        if top + height <= view_top || top >= view_bottom {
            return;
        }
        // Only the part inside the rows the field shows.
        let (clipped_top, clipped_bottom) = (top.max(view_top), (top + height).min(view_bottom));
        let (red, green, blue, alpha) = color.to_rgba();
        canvas.fill_rect(
            Rect::new(
                layout.outline_left,
                clipped_top,
                layout.box_width,
                clipped_bottom - clipped_top,
            ),
            [red, green, blue, alpha],
        );
    }

    /// Draws the line numbers in the margin: each on the first row of its line, standing on that
    /// row's baseline. A row's height is its own (a rendered heading is taller than the code around
    /// it), so each number is placed by the row it belongs to and not by counting rows of one height.
    pub(super) fn paint_gutter(
        &self,
        canvas: &Canvas,
        ctx: &BuildContext,
        layout: &LocalFieldLayout,
        rows_in_view: &[RowInView],
    ) {
        let Some(numbers) = self.line_numbers else {
            return;
        };
        let value = self.controller.value();
        let text = value.snapshot();
        let caret_line = text.byte_to_line(value.byte_of_grapheme(self.cursor.offset()));

        let gutter_width = self.gutter_width();
        let inner_width = (gutter_width - (numbers.gap_before + numbers.gap_after)).max(1.0);
        let markers_left = layout.outline_left + layout.padding_left - gutter_width + numbers.gap_before;
        let marker_column = self.marker_column_width();
        let left = markers_left + marker_column;
        let inner_width = (inner_width - marker_column).max(1.0);
        // With centered numbers the icons are centered too: in the room before the numbers' column (the
        // gap and the icons' own column), as far from the left edge of the margin as from the numbers.
        let icons_left = if numbers.align == LineNumberAlign::Center {
            markers_left - numbers.gap_before * 0.5
        } else {
            markers_left
        };
        self.marker_hits.borrow_mut().clear();
        self.swatch_hits.borrow_mut().clear();
        self.gutter_line_bands.borrow_mut().clear();
        self.has_hover_markers.set(false);
        let mut style = self.field_text_style();
        style.text_overflow = TextOverflow::Clip;
        let align = match numbers.align {
            LineNumberAlign::Left => TextAlign::TopLeft,
            LineNumberAlign::Center => TextAlign::TopCenter,
            LineNumberAlign::Right => TextAlign::TopRight,
        };

        // The numbers' own text metrics: where a number's baseline is in its box.
        let font_size = self.scaled_font_size(&self.text_style);
        let metrics = ctx.canvas.measure_text_metrics_styled(
            "0",
            font_size,
            0.0,
            style.font_family,
            style.font_style,
            style.font_weight.numeric(),
        );
        let number_top_to_baseline = metrics.ascent + metrics.line_gap * 0.5;
        let number_height = (metrics.ascent - metrics.descent + metrics.line_gap).max(1.0);
        // How tall a line of the field's own text is: a row far taller than it has an embedded widget in it.
        let plain_line = metrics.line_height.max(number_height);

        let window_top = layout.geometry.window.as_ref().map_or(0.0, |window| window.y_base);
        let content_top = layout.outline_top + layout.padding_top;
        let text_top = content_top + layout.base_y - layout.scroll_y + window_top;
        let (clip_top, clip_height) = self.clip_rows(layout);

        canvas.push_clip(
            Rect::new(
                layout.outline_left + layout.padding_left - gutter_width,
                clip_top,
                gutter_width,
                clip_height,
            ),
            [0.0; 4].into(),
        );
        // Where a row's number would be, and whether it is in view. A row an embedded widget stands in for
        // is taller than a line and has its number at the top; any other has it on the baseline.
        let plain_top = |baseline: f32| text_top + baseline - number_top_to_baseline;
        let tall_top = |row_top: f32| text_top + row_top + (plain_line - number_height) * 0.5;
        let in_view = |top: f32| top + number_height > clip_top && top < clip_top + clip_height;
        // `row` is a visual row of the laid-out lines: a number on the first row of a line.
        let mut bands = self.gutter_line_bands.borrow_mut();
        // The rows' offsets are of the whole text, and an embed's range is from the start of the window.
        let byte_base = layout.geometry.window.as_ref().map_or(0, |window| window.byte_base);
        let rows: Vec<(usize, f32, f32, f32, bool)> = match layout.geometry.interaction.as_ref() {
            Some(interaction) if !layout.geometry.visual_lines.is_empty() => rows_in_view
                .iter()
                .filter_map(
                    |&RowInView {
                         row,
                         line: number,
                         starts_line,
                     }| {
                        let (row, line) = (&layout.geometry.visual_lines[row], &interaction.lines[row]);
                        // The row's own box: its top, from the baseline, and how tall it is.
                        let row_height = (line.ascent - line.descent + line.line_gap).max(1.0);
                        // Where the row's box starts, above its baseline.
                        let row_top = line.baseline - line.ascent - line.line_gap * 0.5;
                        let band_top = text_top + row_top;
                        let band_bottom = band_top + row_height;
                        let band_visible = band_bottom > clip_top && band_top < clip_top + clip_height;
                        let may_be_tall = row_height > plain_line * 1.3;
                        if !band_visible
                            && !in_view(plain_top(line.baseline))
                            && !(may_be_tall && in_view(tall_top(row_top)))
                        {
                            return None;
                        }
                        if band_visible {
                            bands.push((number, band_top, band_bottom));
                        }
                        starts_line.then_some((
                            number,
                            line.baseline,
                            row_height,
                            row_top,
                            // Whether an embedded widget stands in this row: only a row that is tall can be
                            // drawn for one, so only for those is it looked for.
                            may_be_tall && {
                                let (start, end) = (
                                    row.byte_start.saturating_sub(byte_base),
                                    row.byte_end.saturating_sub(byte_base),
                                );
                                layout
                                    .geometry
                                    .embeds
                                    .iter()
                                    .any(|embed| embed.range.start < end.max(start + 1) && start < embed.range.end)
                            },
                        ))
                    },
                )
                .collect(),
            // An empty text still has its first line, and its number.
            _ => {
                bands.push((0, text_top, (text_top + layout.line_height)));
                vec![(0, layout.line_height, layout.line_height, 0.0, false)]
            }
        };
        drop(bands);
        let hovered_line = self.hovered_gutter_line();
        for (number, baseline, row_height, row_top, embedded) in rows {
            // A row an embedded widget stands in for is taller than a line and has its number on
            // its first line, at the top, and not on the baseline at the bottom.
            let tall = embedded && row_height > plain_line * 1.3;
            let top = if tall { tall_top(row_top) } else { plain_top(baseline) };
            if !in_view(top) {
                continue;
            }
            style.color = if number == caret_line {
                numbers.active_color
            } else {
                numbers.color
            };
            let label = (number + 1).to_string();
            let widget = self.build_text_widget(&label, &style, align);
            let text_context = field_text_context(ctx, inner_width, number_height);
            let _ = widget.computed_size(&text_context);
            let origin = Vec2d { x: left, y: top };
            let recorded = widget.record_local_v2_into(canvas, &text_context, origin, false, |_| {});
            debug_assert!(recorded, "the line numbers are plain text");
            self.paint_marker(canvas, number, top + number_height * 0.5, icons_left, hovered_line);
            self.paint_swatch(
                canvas,
                number,
                (top + number_height * 0.5),
                (layout.outline_left + layout.padding_left),
                numbers.gap_after,
            );
        }
        self.paint_gutter_rules(canvas, icons_left);
        canvas.pop_clip();
    }

    /// Draws the icon of line `number`, if it has one, centred on `center_y` (logical pixels, from the
    /// field's outer origin), and notes where it is for a press to find. `center_y` is the middle of the
    /// number's own box, so the icon is level with its number on any row, plain or tall.
    fn paint_marker(&self, canvas: &Canvas, number: usize, center_y: f32, left: f32, hovered_line: Option<usize>) {
        let Some(markers) = self.gutter_markers.as_ref() else {
            return;
        };
        let Some(marker) = (markers.of_line)(number) else {
            return;
        };
        if let Some(lines) = &marker.hover_lines {
            self.has_hover_markers.set(true);
            if !hovered_line.is_some_and(|line| lines.contains(&line)) {
                return;
            }
        }
        let size = markers.size;
        let rect = Rect::new(left, center_y - size * 0.5, size, size);
        canvas.draw_svg(Arc::clone(&marker.scene), rect, Arc::from(Vec::new()));
        self.marker_hits.borrow_mut().push(MarkerHit {
            x: rect.x,
            y: rect.y,
            size,
            on_press: marker.on_press,
        });
    }

    /// Draws the square of the colors of line `number`, if it has any, in the middle of the `gap` between the numbers and the text,
    /// which ends at `right`, and centred on `center_y`, all in logical pixels from the field's outer origin. Notes where it is for a
    /// press to find.
    fn paint_swatch(&self, canvas: &Canvas, number: usize, center_y: f32, right: f32, gap: f32) {
        /// What sets the square apart from what is behind it, where the two are alike.
        const EDGE: (u8, u8, u8, u8) = (128, 128, 128, 190);
        /// The room that is left between the square and what is on each side of it.
        const CLEAR: f32 = 1.0;
        let Some((markers, swatch_of_line)) = self
            .gutter_markers
            .as_ref()
            .and_then(|markers| Some((markers, markers.swatch_of_line.as_ref()?)))
        else {
            return;
        };
        let side = markers.size.min(gap - 2.0 * CLEAR).floor();
        if side < 1.0 {
            return;
        }
        let Some(swatch) = swatch_of_line(number).filter(|swatch| !swatch.colors.is_empty()) else {
            return;
        };
        let square = Rect::new(
            (right - (gap + side) * 0.5).round(),
            (center_y - side * 0.5).round(),
            side,
            side,
        );
        let radius = side * 0.2;
        let clear = aimer_cupid::utilities::Color::transparent();
        let edge = aimer_cupid::utilities::Color::rgba8(EDGE.0, EDGE.1, EDGE.2, EDGE.3);
        // Whole pixels, so that no line of what is behind shows between two colors.
        let count = swatch.colors.len();
        let left_of = |index: usize| (side * index as f32 / count as f32).round();
        for (index, color) in swatch.colors.iter().enumerate() {
            let (from, to) = (left_of(index), left_of(index + 1));
            let (first, last) = (
                if index == 0 { radius } else { 0.0 },
                if index + 1 == count { radius } else { 0.0 },
            );
            let (red, green, blue, alpha) = color.to_rgba();
            canvas.fill_rect_styled(
                Rect::new(square.x + from, square.y, to - from, side),
                aimer_cupid::utilities::Color::rgba8(red, green, blue, alpha),
                [first, last, last, first],
                [0.0; 4],
                clear,
                [0.0; 4],
                clear,
            );
        }
        canvas.fill_rect_styled(square, clear, [radius; 4], [1.0; 4], edge, [0.0; 4], clear);
        if let Some(on_press) = swatch.on_press {
            self.swatch_hits.borrow_mut().push(LabelHit {
                x: square.x,
                y: square.y,
                width: side,
                height: side,
                on_press,
            });
        }
    }

    /// Draws the rules of the column of icons, which is at `left` (logical pixels from the field's outer origin), beside each
    /// row in view of a line that has one. It is called after the icons are drawn, and goes round those of them there are.
    fn paint_gutter_rules(&self, canvas: &Canvas, left: f32) {
        let Some((markers, rule_of_line)) = self
            .gutter_markers
            .as_ref()
            .and_then(|markers| Some((markers, markers.rule_of_line.as_ref()?)))
        else {
            return;
        };
        let x = left + (markers.size - GutterRule::WIDTH) * 0.5;
        let hits = self.marker_hits.borrow();
        // The line asked about last and what it said, so a line that wraps is asked once.
        let mut asked: Option<(usize, Option<GutterRule>)> = None;
        for &(line, top, bottom) in self.gutter_line_bands.borrow().iter() {
            let rule = match asked {
                Some((last, rule)) if last == line => rule,
                _ => rule_of_line(line),
            };
            asked = Some((line, rule));
            let Some(rule) = rule else {
                continue;
            };
            let (red, green, blue, alpha) = rule.color.to_rgba();
            let mut fill = |from: f32, to: f32| {
                if to > from {
                    canvas.fill_rect(
                        Rect::new(x, from, GutterRule::WIDTH, to - from),
                        [red, green, blue, alpha],
                    );
                }
            };
            // The icon that is in this row, if one is: the rows a wrapped line goes on to have none.
            let icon = hits.iter().find(|hit| {
                let middle = hit.y + hit.size * 0.5;
                middle >= top && middle < bottom
            });
            match icon {
                Some(icon) => {
                    if rule.above {
                        fill(top, icon.y);
                    }
                    if rule.below {
                        fill(icon.y + icon.size, bottom);
                    }
                }
                None if rule.below => fill(top, bottom),
                None => {}
            }
        }
    }

    /// Draws the bars beside the lines that have one: a bar for each row of the line, as tall as the
    /// row, so the bars of a line's rows and of the lines after it are one rule. They are under the
    /// text, and scroll sideways with it.
    pub(super) fn paint_line_bars(&self, canvas: &Canvas, layout: &LocalFieldLayout, rows_in_view: &[RowInView]) {
        let Some(bars) = self.line_bars.as_ref() else {
            return;
        };
        let Some(interaction) = layout.geometry.interaction.as_ref() else {
            return;
        };
        let value = self.controller.value();
        let text = value.snapshot();
        let context = self.highlight_context(&|| text.slice(0..text.len()), None);
        let window_top = layout.geometry.window.as_ref().map_or(0.0, |window| window.y_base);
        let content_top = layout.outline_top + layout.padding_top;
        let text_top = content_top + layout.base_y - layout.scroll_y + window_top;
        let text_left = layout.outline_left + layout.padding_left - self.scroll_x_offset();
        let content_left = layout.outline_left + layout.padding_left;
        let (clip_top, clip_height) = self.clip_rows(layout);

        canvas.push_clip(
            Rect::new(content_left, clip_top, layout.content_width, clip_height),
            [0.0; 4].into(),
        );
        // The line a row belongs to, and what it was asked, so a line that wraps is asked once. The list is kept from line to
        // line, and is made empty before each is asked.
        let mut asked: Option<usize> = None;
        let mut list: Vec<LineBar> = Vec::new();
        // Taken while it is used, since what is asked is the application's and may do anything.
        let mut kept = self.steady_bars.take();
        kept.keep_for(self.controller.revision(), &context);
        for &RowInView { row, line: number, .. } in rows_in_view {
            let line = &interaction.lines[row];
            // A row that is clipped away is not asked about: its bar would be found for nothing.
            let height = (line.ascent - line.descent + line.line_gap).max(1.0);
            let top = text_top + line.baseline - line.ascent - line.line_gap * 0.5;
            if top + height <= clip_top || top >= clip_top + clip_height {
                continue;
            }
            if asked != Some(number) {
                list.clear();
                if let Some(steady) = &bars.steady {
                    kept.extend_with(number, &mut list, |list| steady(number, &context, list));
                }
                (bars.of_line)(number, &context, &mut list);
                asked = Some(number);
            }
            for bar in &list {
                let (red, green, blue, alpha) = bar.color.to_rgba();
                canvas.fill_rect(
                    Rect::new(
                        (text_left + aimer_widget::snap_to_device_pixel(bar.offset, self.device_scale.get())),
                        top,
                        bar.width.unwrap_or(bars.width),
                        height,
                    ),
                    [red, green, blue, alpha],
                );
            }
        }
        *self.steady_bars.borrow_mut() = kept;
        canvas.pop_clip();
    }
}
