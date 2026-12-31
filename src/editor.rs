use std::borrow::Cow;
use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId,
    InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PaintQuad, Pixels, Point, Render, ShapedLine, SharedString, Style, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative,
    size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme;

actions!(
    text_editor,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        Up,
        Down,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectAll,
        Enter,
        Tab,
        Paste,
        Cut,
        Copy,
    ]
);

#[derive(Clone, Debug)]
pub enum TextInputEvent {
    Submit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TextInputKind {
    Field,
    Password,
    Code,
}

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    kind: TextInputKind,
    submit_on_enter: bool,
    last_lines: Option<Vec<ShapedLine>>,
    last_line_starts: Vec<usize>,
    last_bounds: Option<Bounds<Pixels>>,
    last_line_height: Pixels,
    is_selecting: bool,
}

impl TextInput {
    pub fn field(
        cx: &mut Context<Self>,
        placeholder: impl Into<SharedString>,
        initial: impl Into<SharedString>,
    ) -> Self {
        Self::new_with(cx, placeholder, initial, TextInputKind::Field, false)
    }

    /// Single-line field that emits [`TextInputEvent::Submit`] when Enter is pressed.
    pub fn submit_field(
        cx: &mut Context<Self>,
        placeholder: impl Into<SharedString>,
        initial: impl Into<SharedString>,
    ) -> Self {
        Self::new_with(cx, placeholder, initial, TextInputKind::Field, true)
    }

    pub fn password(
        cx: &mut Context<Self>,
        placeholder: impl Into<SharedString>,
        initial: impl Into<SharedString>,
    ) -> Self {
        Self::new_with(cx, placeholder, initial, TextInputKind::Password, false)
    }

    pub fn code(
        cx: &mut Context<Self>,
        placeholder: impl Into<SharedString>,
        initial: impl Into<SharedString>,
    ) -> Self {
        Self::new_with(cx, placeholder, initial, TextInputKind::Code, false)
    }

    fn new_with(
        cx: &mut Context<Self>,
        placeholder: impl Into<SharedString>,
        initial: impl Into<SharedString>,
        kind: TextInputKind,
        submit_on_enter: bool,
    ) -> Self {
        let content: SharedString = initial.into();
        let end = content.len();
        Self {
            focus_handle: cx.focus_handle(),
            content,
            placeholder: placeholder.into(),
            selected_range: end..end,
            selection_reversed: false,
            marked_range: None,
            kind,
            submit_on_enter,
            last_lines: None,
            last_line_starts: Vec::new(),
            last_bounds: None,
            last_line_height: px(20.),
            is_selecting: false,
        }
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub fn set_content(&mut self, content: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.content = content.into();
        let end = self.content.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    fn is_multiline(&self) -> bool {
        self.kind == TextInputKind::Code
    }

    fn is_masked(&self) -> bool {
        self.kind == TextInputKind::Password
    }

    fn display_content(&self) -> SharedString {
        if self.is_masked() {
            "•".repeat(self.content.chars().count()).into()
        } else {
            self.content.clone()
        }
    }

    fn display_index(&self, content_offset: usize) -> usize {
        if self.is_masked() {
            let offset = content_offset.min(self.content.len());
            let chars = self.content[..offset].chars().count();
            chars * '•'.len_utf8()
        } else {
            content_offset
        }
    }

    fn content_offset_from_display(&self, display_offset: usize) -> usize {
        if self.is_masked() {
            let chars = display_offset / '•'.len_utf8();
            self.byte_offset_for_char(chars)
        } else {
            display_offset
        }
    }

    fn byte_offset_for_char(&self, char_index: usize) -> usize {
        self.content
            .char_indices()
            .nth(char_index)
            .map(|(offset, _)| offset)
            .unwrap_or(self.content.len())
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let target = self.previous_boundary(self.cursor_offset());
            self.move_to(target, window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx);
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let target = self.next_boundary(self.cursor_offset());
            self.move_to(target, window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx);
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(true, false, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(false, false, window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(true, true, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(false, true, window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let offset = if self.is_multiline() {
            let starts = line_starts(&self.content);
            let cursor = self.cursor_offset();
            let line = starts
                .partition_point(|&start| start <= cursor)
                .saturating_sub(1);
            starts[line]
        } else {
            0
        };
        self.move_to(offset, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let offset = if self.is_multiline() {
            let starts = line_starts(&self.content);
            let cursor = self.cursor_offset();
            let line = starts
                .partition_point(|&start| start <= cursor)
                .saturating_sub(1);
            line_end(&self.content, line, &starts)
        } else {
            self.content.len()
        };
        self.move_to(offset, window, cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_multiline() {
            self.replace_text_in_range(None, "\n", window, cx);
        } else if self.submit_on_enter {
            cx.emit(TextInputEvent::Submit);
        }
    }

    fn tab(&mut self, _: &Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_multiline() {
            self.replace_text_in_range(None, "  ", window, cx);
        }
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let previous = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == previous {
                window.play_system_bell();
                return;
            }
            self.select_to(previous, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                window.play_system_bell();
                return;
            }
            self.select_to(next, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.is_selecting = true;
        window.request_virtual_keyboard();

        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn move_vertical(
        &mut self,
        up: bool,
        select: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_multiline() {
            return;
        }
        let starts = line_starts(&self.content);
        if starts.len() <= 1 {
            return;
        }
        let cursor = self.cursor_offset();
        let line = starts
            .partition_point(|&start| start <= cursor)
            .saturating_sub(1);
        let target = if up {
            line.saturating_sub(1)
        } else {
            (line + 1).min(starts.len() - 1)
        };
        if target == line {
            return;
        }

        let line_start = starts[line];
        let line_end_offset = line_end(&self.content, line, &starts);
        let column = cursor.min(line_end_offset).saturating_sub(line_start);

        let x = self
            .last_lines
            .as_ref()
            .and_then(|lines| lines.get(line))
            .map(|shaped| shaped.x_for_index(column));

        let target_start = starts[target];
        let target_end = line_end(&self.content, target, &starts);
        let target_len = target_end - target_start;
        let target_column = match (
            x,
            self.last_lines.as_ref().and_then(|lines| lines.get(target)),
        ) {
            (Some(x), Some(shaped)) => shaped.closest_index_for_x(x).min(target_len),
            _ => column.min(target_len),
        };

        let offset = target_start + target_column;
        if select {
            self.select_to(offset, window, cx);
        } else {
            self.move_to(offset, window, cx);
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(lines)) = (self.last_bounds.as_ref(), self.last_lines.as_ref())
        else {
            return 0;
        };
        if lines.is_empty() {
            return 0;
        }

        if self.is_masked() {
            let line = &lines[0];
            let display_index = line
                .closest_index_for_x(position.x - bounds.left())
                .min(line.len());
            return self.content_offset_from_display(display_index);
        }

        let y = (position.y - bounds.top()).as_f32().max(0.0);
        let line_height = self.last_line_height.as_f32().max(1.0);
        let line_index = ((y / line_height).floor() as usize).min(lines.len() - 1);
        let line = &lines[line_index];
        let start = self.last_line_starts.get(line_index).copied().unwrap_or(0);
        let end = if line_index + 1 < self.last_line_starts.len() {
            self.last_line_starts[line_index + 1].saturating_sub(1)
        } else {
            self.content.len()
        };
        let local = line
            .closest_index_for_x(position.x - bounds.left())
            .min(end.saturating_sub(start));
        (start + local).min(self.content.len())
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

impl EventEmitter<TextInputEvent> for TextInput {}

fn line_starts(content: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, byte) in content.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(index + 1);
        }
    }
    starts
}

fn line_end(content: &str, line: usize, starts: &[usize]) -> usize {
    if line + 1 < starts.len() {
        starts[line + 1].saturating_sub(1)
    } else {
        content.len()
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let sanitized: Cow<'_, str> = if self.is_multiline() {
            Cow::Borrowed(new_text)
        } else {
            Cow::Owned(new_text.replace(['\n', '\r'], " "))
        };
        let new_text = sanitized.as_ref();

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let sanitized: Cow<'_, str> = if self.is_multiline() {
            Cow::Borrowed(new_text)
        } else {
            Cow::Owned(new_text.replace(['\n', '\r'], " "))
        };
        let new_text = sanitized.as_ref();

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;

        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        self.selection_bounds_for_range_utf8(range, bounds)
            .into_iter()
            .next()
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        self.selection_bounds_for_range_utf8(range, bounds)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.last_bounds?;
        let utf8_index = self.index_for_mouse_position(point);
        Some(self.offset_to_utf16(utf8_index))
    }
}

impl TextInput {
    fn selection_bounds_for_range_utf8(
        &self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
    ) -> Vec<Bounds<Pixels>> {
        let Some(lines) = &self.last_lines else {
            return Vec::new();
        };
        if lines.is_empty() {
            return Vec::new();
        }
        let base = self.last_bounds.unwrap_or(bounds);
        let line_height = self.last_line_height;
        let start = self.display_index(range.start);
        let end = self.display_index(range.end);

        if self.is_masked() {
            let line = &lines[0];
            let x1 = line.x_for_index(start.min(line.len()));
            let x2 = line.x_for_index(end.min(line.len()));
            return vec![Bounds::from_corners(
                point(base.left() + x1, base.top()),
                point(base.left() + x2, base.top() + line_height),
            )];
        }

        let mut result = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            let line_start = self.last_line_starts.get(index).copied().unwrap_or(0);
            let line_end_offset = if index + 1 < self.last_line_starts.len() {
                self.last_line_starts[index + 1].saturating_sub(1)
            } else {
                self.content.len()
            };
            if end < line_start || start > line_end_offset {
                continue;
            }
            let local_start = start
                .saturating_sub(line_start)
                .min(line_end_offset.saturating_sub(line_start));
            let local_end = end
                .saturating_sub(line_start)
                .min(line_end_offset.saturating_sub(line_start));
            let x1 = line.x_for_index(local_start);
            let x2 = line.x_for_index(local_end);
            result.push(Bounds::from_corners(
                point(base.left() + x1, base.top() + line_height * index as f32),
                point(
                    base.left() + x2,
                    base.top() + line_height * (index + 1) as f32,
                ),
            ));
        }
        result
    }
}

struct EditorElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    lines: Vec<ShapedLine>,
    line_starts: Vec<usize>,
    line_height: Pixels,
    selections: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.input.read(cx);
        let line_count = if input.content.is_empty() {
            input.placeholder.split('\n').count().max(1)
        } else if input.is_masked() || !input.is_multiline() {
            1
        } else {
            input.content.split('\n').count().max(1)
        };
        let line_height = window.line_height();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = (line_height * line_count as f32).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let font = style.font();

        let is_placeholder = input.content.is_empty() && !input.placeholder.is_empty();
        let display: SharedString = if is_placeholder {
            input.placeholder.clone()
        } else {
            input.display_content()
        };
        let base_color = if is_placeholder {
            style.color.opacity(0.35)
        } else {
            style.color
        };
        let marked = if is_placeholder || input.is_masked() {
            None
        } else {
            input.marked_range.clone()
        };

        let make_run = |len: usize, color: gpui::Hsla, underline: Option<UnderlineStyle>| TextRun {
            len,
            font: font.clone(),
            color,
            background_color: None,
            underline,
            strikethrough: None,
        };

        let mut lines: Vec<ShapedLine> = Vec::new();
        let mut line_starts: Vec<usize> = Vec::new();
        let mut offset = 0usize;

        for raw_line in display.split('\n') {
            line_starts.push(offset);
            let line_len = raw_line.len();

            let (line_text, runs): (SharedString, Vec<TextRun>) = if line_len == 0 {
                (" ".into(), vec![make_run(1, base_color, None)])
            } else {
                let mut runs = Vec::new();
                let mut covered = 0usize;
                if let Some(marked_range) = &marked {
                    let line_start = offset;
                    let line_end = offset + line_len;
                    if marked_range.start < line_end && marked_range.end > line_start {
                        let mark_start = marked_range.start.max(line_start) - line_start;
                        let mark_end = marked_range.end.min(line_end) - line_start;
                        if mark_start > 0 {
                            runs.push(make_run(mark_start, base_color, None));
                        }
                        if mark_end > mark_start {
                            runs.push(make_run(
                                mark_end - mark_start,
                                base_color,
                                Some(UnderlineStyle {
                                    color: Some(base_color),
                                    thickness: px(1.0),
                                    wavy: false,
                                }),
                            ));
                        }
                        covered = mark_end;
                    }
                }
                if runs.is_empty() {
                    runs.push(make_run(line_len, base_color, None));
                } else if covered < line_len {
                    runs.push(make_run(line_len - covered, base_color, None));
                }
                (raw_line.to_string().into(), runs)
            };

            let shaped = window
                .text_system()
                .shape_line(line_text, font_size, &runs, None);
            lines.push(shaped);
            offset += line_len + 1;
        }

        let origin = point(bounds.left(), bounds.top());
        let mut cursor_quad = None;
        let mut selections: Vec<PaintQuad> = Vec::new();

        if !is_placeholder {
            let selected = input.selected_range.clone();
            let cursor_offset = input.cursor_offset();

            if input.is_masked() {
                let line = &lines[0];
                if selected.is_empty() {
                    let x = line.x_for_index(input.display_index(cursor_offset).min(line.len()));
                    cursor_quad = Some(fill(
                        Bounds::new(point(origin.x + x, origin.y), size(px(2.), line_height)),
                        theme::cursor(),
                    ));
                } else {
                    let x1 = line.x_for_index(input.display_index(selected.start).min(line.len()));
                    let x2 = line.x_for_index(input.display_index(selected.end).min(line.len()));
                    selections.push(fill(
                        Bounds::from_corners(
                            point(origin.x + x1, origin.y),
                            point(origin.x + x2, origin.y + line_height),
                        ),
                        theme::selection(),
                    ));
                }
            } else {
                if !selected.is_empty() {
                    for (index, line) in lines.iter().enumerate() {
                        let line_start = line_starts[index];
                        let line_end_offset = if index + 1 < line_starts.len() {
                            line_starts[index + 1].saturating_sub(1)
                        } else {
                            input.content.len()
                        };
                        if selected.end <= line_start || selected.start > line_end_offset {
                            continue;
                        }
                        let local_start = selected
                            .start
                            .saturating_sub(line_start)
                            .min(line_end_offset.saturating_sub(line_start));
                        let local_end = selected
                            .end
                            .saturating_sub(line_start)
                            .min(line_end_offset.saturating_sub(line_start));
                        let x_start = line.x_for_index(local_start);
                        let mut x_end = line.x_for_index(local_end);
                        if selected.end > line_end_offset {
                            x_end = x_end.max(line.width()) + px(6.);
                        }
                        if x_end < x_start {
                            continue;
                        }
                        selections.push(fill(
                            Bounds::from_corners(
                                point(origin.x + x_start, origin.y + line_height * index as f32),
                                point(
                                    origin.x + x_end,
                                    origin.y + line_height * (index + 1) as f32,
                                ),
                            ),
                            theme::selection(),
                        ));
                    }
                } else {
                    let cursor_line = line_starts
                        .partition_point(|&start| start <= cursor_offset)
                        .saturating_sub(1)
                        .min(lines.len() - 1);
                    let line = &lines[cursor_line];
                    let line_start = line_starts[cursor_line];
                    let line_end_offset = if cursor_line + 1 < line_starts.len() {
                        line_starts[cursor_line + 1].saturating_sub(1)
                    } else {
                        input.content.len()
                    };
                    let column = cursor_offset
                        .saturating_sub(line_start)
                        .min(line_end_offset.saturating_sub(line_start));
                    let x = line.x_for_index(column);
                    cursor_quad = Some(fill(
                        Bounds::new(
                            point(origin.x + x, origin.y + line_height * cursor_line as f32),
                            size(px(2.), line_height),
                        ),
                        theme::cursor(),
                    ));
                }
            }
        }

        PrepaintState {
            lines,
            line_starts,
            line_height,
            selections,
            cursor: cursor_quad,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        for selection in prepaint.selections.drain(..) {
            window.paint_quad(selection);
        }

        let line_height = prepaint.line_height;
        for (index, line) in prepaint.lines.iter().enumerate() {
            let origin = point(bounds.left(), bounds.top() + line_height * index as f32);
            let _ = line.paint(origin, line_height, TextAlign::Left, None, window, cx);
        }

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        let lines = std::mem::take(&mut prepaint.lines);
        let line_starts = std::mem::take(&mut prepaint.line_starts);
        self.input.update(cx, |input, _cx| {
            input.last_lines = Some(lines);
            input.last_line_starts = line_starts;
            input.last_bounds = Some(bounds);
            input.last_line_height = line_height;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (font_family, font_size) = match self.kind {
            TextInputKind::Code => (theme::MONO_FONT, px(13.)),
            _ => (theme::UI_FONT, px(13.)),
        };
        let key_context = if self.is_multiline() {
            "TextInput MultilineTextInput"
        } else {
            "TextInput"
        };

        div()
            .key_context(key_context)
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .font_family(font_family)
            .text_size(font_size)
            .line_height(px(20.))
            .text_color(theme::text())
            .child(EditorElement { input: cx.entity() })
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
