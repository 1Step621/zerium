use std::rc::Rc;

use ::ui::{
    ActiveTheme as _, Icon, IndexPath,
    list::{List, ListDelegate, ListEvent, ListItem},
};
use gpui::{
    App, Context, DismissEvent, Edges, Entity, EventEmitter, FocusHandle, Render, SharedString,
    Subscription, Task, Window, div, prelude::*, px,
};

#[derive(Clone)]
pub(crate) struct SearchPickerEntry<T> {
    label: SharedString,
    icon: Option<Icon>,
    category: SharedString,
    category_order: usize,
    searchable_text: String,
    value: T,
}

impl<T> SearchPickerEntry<T> {
    pub(crate) fn new(
        label: impl Into<SharedString>,
        category: impl Into<SharedString>,
        value: T,
    ) -> Self {
        let label = label.into();
        let category = category.into();
        let searchable_text = format!("{label}\n{category}").to_lowercase();
        Self {
            label,
            icon: None,
            category,
            category_order: usize::MAX,
            searchable_text,
            value,
        }
    }

    pub(crate) fn category_order(mut self, order: usize) -> Self {
        self.category_order = order;
        self
    }

    pub(crate) fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub(crate) fn search_terms<S>(mut self, terms: impl IntoIterator<Item = S>) -> Self
    where
        S: AsRef<str>,
    {
        for term in terms {
            self.searchable_text.push('\n');
            self.searchable_text.push_str(&term.as_ref().to_lowercase());
        }
        self
    }
}

struct SearchPickerSection {
    category: SharedString,
    category_order: usize,
    entry_indices: Vec<usize>,
}

struct SearchPickerDelegate<T> {
    entries: Vec<SearchPickerEntry<T>>,
    visible_sections: Vec<SearchPickerSection>,
    selected_index: Option<IndexPath>,
    empty_message: SharedString,
}

impl<T> SearchPickerDelegate<T> {
    fn new(mut entries: Vec<SearchPickerEntry<T>>, empty_message: SharedString) -> Self {
        entries.sort_by_cached_key(|entry| {
            (
                entry.category_order,
                entry.category.clone(),
                entry.label.to_lowercase(),
            )
        });
        let visible_sections = Self::matching_sections(&entries, "");
        Self {
            entries,
            visible_sections,
            selected_index: None,
            empty_message,
        }
    }

    fn matching_sections(
        entries: &[SearchPickerEntry<T>],
        query: &str,
    ) -> Vec<SearchPickerSection> {
        let tokens = query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        let mut sections = Vec::<SearchPickerSection>::new();
        for (index, entry) in entries.iter().enumerate().filter(|(_, entry)| {
            tokens
                .iter()
                .all(|token| entry.searchable_text.contains(token))
        }) {
            match sections.last_mut() {
                Some(section)
                    if section.category == entry.category
                        && section.category_order == entry.category_order =>
                {
                    section.entry_indices.push(index);
                }
                _ => sections.push(SearchPickerSection {
                    category: entry.category.clone(),
                    category_order: entry.category_order,
                    entry_indices: vec![index],
                }),
            }
        }
        sections
    }

    fn entry(&self, index: IndexPath) -> Option<&SearchPickerEntry<T>> {
        let entry_index = self
            .visible_sections
            .get(index.section)?
            .entry_indices
            .get(index.row)?;
        self.entries.get(*entry_index)
    }

    fn selected_value(&self) -> Option<&T> {
        self.entry(self.selected_index?).map(|entry| &entry.value)
    }
}

impl<T: Clone + 'static> ListDelegate for SearchPickerDelegate<T> {
    type Item = ListItem;

    fn sections_count(&self, _: &App) -> usize {
        self.visible_sections.len()
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.visible_sections
            .get(section)
            .map_or(0, |section| section.entry_indices.len())
    }

    fn render_item(
        &self,
        ix: IndexPath,
        _: &mut Window,
        _: &mut Context<List<Self>>,
    ) -> Option<Self::Item> {
        let entry = self.entry(ix)?;
        Some(
            ListItem::new(ix).h(px(28.)).px_2().py_0().text_sm().child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(entry.icon.clone(), |this, icon| {
                        this.child(icon.size(px(16.)))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(entry.label.clone()),
                    ),
            ),
        )
    }

    fn render_section_header(
        &self,
        section: usize,
        _: &mut Window,
        cx: &mut Context<List<Self>>,
    ) -> Option<impl IntoElement> {
        let category = self.visible_sections.get(section)?.category.clone();
        (!category.is_empty()).then(|| {
            div()
                .w_full()
                .h(px(24.))
                .flex()
                .items_end()
                .px_2()
                .pb_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(category)
        })
    }

    fn render_empty(&self, _: &mut Window, cx: &mut Context<List<Self>>) -> impl IntoElement {
        div()
            .px_3()
            .py_6()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(self.empty_message.clone())
    }

    fn perform_search(
        &mut self,
        query: &str,
        _: &mut Window,
        _: &mut Context<List<Self>>,
    ) -> Task<()> {
        self.visible_sections = Self::matching_sections(&self.entries, query);
        self.selected_index = (!self.visible_sections.is_empty()).then(IndexPath::default);
        Task::ready(())
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<List<Self>>,
    ) {
        self.selected_index = ix;
    }
}

type ConfirmHandler<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

pub(crate) struct SearchPicker<T: Clone + 'static> {
    list: Entity<List<SearchPickerDelegate<T>>>,
    on_confirm: ConfirmHandler<T>,
    confirmed: bool,
    _list_subscription: Subscription,
}

impl<T: Clone + 'static> SearchPicker<T> {
    pub(crate) fn new(
        entries: Vec<SearchPickerEntry<T>>,
        placeholder: impl Into<SharedString>,
        empty_message: impl Into<SharedString>,
        on_confirm: impl Fn(T, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let list = cx.new(|cx| {
            List::new(
                SearchPickerDelegate::new(entries, empty_message.into()),
                window,
                cx,
            )
            .max_h(px(360.))
            .paddings(Edges::all(px(4.)))
        });
        if !list.read(cx).delegate().visible_sections.is_empty() {
            list.update(cx, |list, cx| {
                list.set_selected_index(Some(IndexPath::default()), window, cx);
            });
        }
        if let Some(input) = list.read(cx).query_input().cloned() {
            input.update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx);
            });
        }
        let list_subscription = cx.subscribe_in(
            &list,
            window,
            |this, list, event: &ListEvent, window, cx| match (event, this.confirmed) {
                (ListEvent::Confirm(_), false) => {
                    let Some(value) = list.read(cx).delegate().selected_value().cloned() else {
                        return;
                    };
                    this.confirmed = true;
                    (this.on_confirm)(value, window, cx);
                    cx.emit(DismissEvent);
                }
                (ListEvent::Cancel, _) => cx.emit(DismissEvent),
                _ => {}
            },
        );
        Self {
            list,
            on_confirm: Rc::new(on_confirm),
            confirmed: false,
            _list_subscription: list_subscription,
        }
    }
}

impl<T: Clone + 'static> EventEmitter<DismissEvent> for SearchPicker<T> {}

impl<T: Clone + 'static> gpui::Focusable for SearchPicker<T> {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.focus_handle(cx)
    }
}

impl<T: Clone + 'static> Render for SearchPicker<T> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(320.)).child(self.list.clone())
    }
}
