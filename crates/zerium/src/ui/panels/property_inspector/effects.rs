//! Effect insertion and the lifetime of its searchable picker.
use rust_i18n::t;

use crate::{
    app::storage::config::defaults::{self, DefaultsTarget},
    ui::panels::property_inspector::*,
};

impl PropertyInspector {
    pub(crate) fn can_add_effect(&self, cx: &App) -> bool {
        let editor = self.editor.read(cx);
        self.inspector_item_id(cx)
            .and_then(|id| editor.item(id))
            .is_some_and(|item| {
                item.scene_id().is_some()
                    || item
                        .schema()
                        .is_some_and(|schema| schema.render().is_some())
            })
    }

    pub(crate) fn open_effect_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker) = self.effect_picker.clone() {
            picker.focus_handle(cx).focus(window, cx);
            return;
        }
        if !self.can_add_effect(cx) {
            return;
        }
        let picker = effect_search_picker(&self.editor, cx.entity(), window, cx);
        cx.subscribe(&picker, |this, _, _: &DismissEvent, cx| {
            this.effect_picker = None;
            cx.notify();
        })
        .detach();
        picker.focus_handle(cx).focus(window, cx);
        self.effect_picker = Some(picker);
        cx.notify();
    }
}

pub(crate) fn effect_search_picker(
    editor: &Entity<TimelineEditor>,
    inspector: Entity<PropertyInspector>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<SearchPicker<EffectPickerTarget>> {
    let entries = editor
        .read(cx)
        .plugin_registry()
        .effects()
        .iter()
        .map(|((plugin_id, effect_id), effect)| {
            SearchPickerEntry::new(
                effect.label().to_owned(),
                t!(format!("category.{}", effect.category().id())).to_string(),
                (plugin_id.to_owned(), effect_id.to_owned()),
            )
            .category_order(effect.category() as usize)
            .icon(crate::ui::icon(effect.icon()))
            .search_terms(
                [plugin_id.as_str(), effect_id.as_str()]
                    .into_iter()
                    .chain(effect.tags().iter().map(String::as_str)),
            )
        })
        .collect();
    let inspector = inspector.downgrade();
    cx.new(|cx| {
        SearchPicker::new(
            entries,
            t!("inspector.search_effects").to_string(),
            t!("app.no_matching_candidates").to_string(),
            move |target, _, cx| {
                let _ = inspector.update(cx, |inspector, cx| inspector.add_effect(target, cx));
            },
            window,
            cx,
        )
    })
}

impl PropertyInspector {
    fn add_effect(&mut self, target: EffectPickerTarget, cx: &mut Context<Self>) {
        let (plugin_id, effect_id) = target;
        let Some(item_id) = self.inspector_item_id(cx) else {
            return;
        };
        let result = self.editor.update(cx, |editor, cx| {
            let target = DefaultsTarget::Effect {
                plugin_id: plugin_id.clone(),
                effect_id: effect_id.clone(),
            };
            let overrides = defaults::overrides(cx, &target);
            let result = editor.add_item_effect(item_id, &plugin_id, &effect_id, overrides);
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        match result {
            Ok(instance_id) => self.inspector_selection.update(cx, |selection, cx| {
                selection.set_effect(&self.editor, Some((item_id, instance_id)), cx);
            }),
            Err(error) => self.notifications.update(cx, |notifications, cx| {
                notifications.push(
                    t!("inspector.add_effect_failed", error = error).to_string(),
                    cx,
                );
            }),
        }
    }
}
