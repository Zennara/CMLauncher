use super::super::{Action, Page};
use eframe::egui::{self, Id, Response};

// Cards lay out buttons from right to left, so Tab order is the opposite
// of what a player sees. Keep just the enabled widget IDs in visual order.
#[derive(Default)]
pub(in crate::app) struct Row([Option<Id>; 5]);

impl Row {
    pub(in crate::app) fn track(&mut self, column: usize, response: Response) -> Response {
        self.0[column] = response.enabled().then_some(response.id);
        response
    }

    fn first(&self) -> Option<Id> {
        self.0.iter().flatten().next().copied()
    }
}

#[derive(Default)]
pub(in crate::app) struct Navigation {
    page: Option<Page>,
    pub(super) controller: bool,
    pub(super) hints: Option<crate::controller::Family>,
    rows: Vec<Row>,
    selected: Option<usize>,
    pub(in crate::app) bar: Row,
    choices: Vec<Id>,
    popup_button: Option<Id>,
    opening_popup: bool,
    enter_library: bool,
    scroll_to: Option<Id>,
}

impl Navigation {
    pub(in crate::app) fn begin(
        &mut self,
        page: Page,
        focus_selected: bool,
        controller: bool,
        hints: Option<crate::controller::Family>,
    ) {
        if self.page != Some(page) || self.bar.0.contains(&self.scroll_to) {
            self.scroll_to = None;
        }
        self.opening_popup = self.popup_button.take().is_none() || self.page != Some(page);
        self.page = Some(page);
        self.controller = controller;
        self.hints = hints;
        self.enter_library = focus_selected;
        self.rows.clear();
        self.selected = None;
        self.choices.clear();
        self.bar = Row::default();
    }

    pub(super) fn targets(&self, row: &Row) -> bool {
        self.scroll_to.is_some_and(|id| row.0.contains(&Some(id)))
    }

    pub(in crate::app) fn row(&mut self, row: Row, bounds: &Response, selected: bool) -> bool {
        if self.enter_library && selected {
            if let Some(id) = row.first() {
                bounds.ctx.memory_mut(|m| m.request_focus(id));
                self.scroll_to = Some(id);
            }
        }
        if self.targets(&row) {
            bounds.scroll_to_me(None);
            self.scroll_to = None;
        }
        let focus = bounds.ctx.memory(|m| m.focused());
        let focused = if self.controller {
            focus.map_or(selected, |id| row.0.contains(&Some(id)))
        } else {
            selected
        };
        if selected {
            self.selected.get_or_insert(self.rows.len());
        }
        self.rows.push(row);
        focused
    }

    pub(super) fn select_current_row(&mut self) {
        // A direction can arrive immediately after a click, before another UI pass.
        self.selected = self.rows.len().checked_sub(1);
    }

    pub(in crate::app) fn choice(&mut self, item: Response, selected: bool) -> bool {
        let clicked = item.clicked();
        self.choices.push(item.id);
        if self.opening_popup && selected {
            item.request_focus();
            item.scroll_to_me(None);
        } else if self.scroll_to == Some(item.id) {
            item.scroll_to_me(None);
            self.scroll_to = None;
        }
        clicked
    }

    pub(in crate::app) fn picker(&mut self, picker: egui::InnerResponse<Option<()>>) {
        self.popup(&picker);
        self.bar.track(0, picker.response);
    }

    pub(super) fn popup(&mut self, popup: &egui::InnerResponse<Option<()>>) {
        if popup.inner.is_some() {
            self.popup_button = Some(popup.response.id);
            if !egui::Popup::is_any_open(&popup.response.ctx) {
                self.close_popup(&popup.response.ctx);
            }
        }
    }

    pub(in crate::app) fn close_popup(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.popup_button.take() {
            ctx.memory_mut(|m| m.request_focus(id));
            self.choices.clear();
        }
    }

    pub(in crate::app) fn focused_action(&self, ctx: &egui::Context) -> Option<Id> {
        let id = ctx.memory(|m| m.focused())?;
        self.rows
            .iter()
            .any(|row| row.0.contains(&Some(id)))
            .then_some(id)
    }

    pub(in crate::app) fn guard_accept(&mut self, ctx: &egui::Context, page: Page) -> bool {
        if !matches!(page, Page::Library | Page::ReduxLibrary) || egui::Popup::is_any_open(ctx) {
            return false;
        }
        // A must never activate a header or a name left focused by keyboard input.
        let Some(id) = self.focused_action(ctx).filter(|_| self.page == Some(page)) else {
            return true;
        };
        if ctx
            .read_response(id)
            .is_none_or(|r| !r.interact_rect.contains(r.rect.center()))
        {
            self.scroll_to = Some(id);
            return true;
        }
        false
    }

    pub(in crate::app) fn navigate(
        &mut self,
        ctx: &egui::Context,
        page: Page,
        action: Action,
    ) -> bool {
        if self.page != Some(page) {
            return matches!(page, Page::Library | Page::ReduxLibrary)
                && !egui::Popup::is_any_open(ctx);
        }
        let focused = ctx.memory(|m| m.focused());
        let target = if egui::Popup::is_any_open(ctx) {
            if self.popup_button.is_none() {
                return false;
            }
            if self.choices.is_empty() {
                return true;
            }
            let index = self.choices.iter().position(|&id| Some(id) == focused);
            let next = match (index, action) {
                (Some(i), Action::Up) => i.saturating_sub(1),
                (Some(i), Action::Down) => (i + 1).min(self.choices.len() - 1),
                (Some(i), _) => i,
                (None, _) => 0,
            };
            Some(self.choices[next])
        } else if matches!(page, Page::Library | Page::ReduxLibrary) {
            self.neighbor(focused, action)
        } else {
            return false;
        };
        if let Some(id) = target {
            ctx.memory_mut(|m| m.request_focus(id));
            self.scroll_to = Some(id);
        }
        true
    }

    fn neighbor(&self, focused: Option<Id>, action: Action) -> Option<Id> {
        // A new row starts at its primary action, even when leaving Folder or More.
        let Some((index, column)) = self
            .rows
            .iter()
            .enumerate()
            .find_map(|(index, row)| {
                let column = row.0.iter().position(|id| id.is_some() && *id == focused)?;
                Some((index, column))
            })
            .or_else(|| {
                let index = self.selected?;
                let column = self.rows[index].0.iter().position(Option::is_some)?;
                Some((index, column))
            })
        else {
            return self.rows.iter().find_map(Row::first);
        };
        let row = &self.rows[index];
        match action {
            Action::Left => row.0[..column].iter().rev().flatten().next().copied(),
            Action::Right => row.0[column + 1..].iter().flatten().next().copied(),
            Action::Up => self.rows[..index].iter().rev().find_map(Row::first),
            Action::Down => self.rows.iter().skip(index + 1).find_map(Row::first),
            _ => None,
        }
    }
}
