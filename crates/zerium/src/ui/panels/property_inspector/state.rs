use crate::ui::panels::property_inspector::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct InspectorSource {
    item_id: ItemId,
    property_ids: Vec<String>,
    property_layout_revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum PropertySection {
    Item(ItemId),
    Effect(ItemId, EffectInstanceId),
}

impl PropertyInspector {
    pub(super) fn toggle_section(
        &mut self,
        section: PropertySection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_number_drag(cx);
        self.focus_handle.focus(window, cx);
        if !self.collapsed_sections.remove(&section) {
            self.collapsed_sections.insert(section);
        }
        cx.notify();
    }

    pub(super) fn sync_from_editor(&mut self, cx: &mut Context<Self>) {
        if self.scope.sync(&self.session, &self.editor, cx) {
            self.finish_number_drag(cx);
            self.item_id = None;
            self.effect_picker = None;
            self.collapsed_sections.clear();
            self.source = None;
        }
        let source = {
            let editor = self.editor.read(cx);
            self.collapsed_sections.retain(|section| match section {
                PropertySection::Item(id) => editor.item(*id).is_some(),
                PropertySection::Effect(item_id, effect_id) => editor
                    .item(*item_id)
                    .is_some_and(|item| item.effect(*effect_id).is_some()),
            });
            self.item_id = self
                .item_id
                .filter(|id| editor.is_item_selected(*id))
                .or_else(|| editor.selected_item_ids().first().copied());
            let selected = self.inspector_item_id(cx).and_then(|id| editor.item(id));
            selected.map(|item| InspectorSource {
                item_id: item.id(),
                property_layout_revision: editor.property_layout_revision(),
                property_ids: editor
                    .property_schemas(item, None)
                    .into_iter()
                    .map(|schema| schema.id().to_owned())
                    .collect(),
            })
        };
        if self.source != source {
            self.finish_number_drag(cx);
            if self.source.as_ref().map(|source| source.item_id)
                != source.as_ref().map(|source| source.item_id)
            {
                self.inspector_selection.update(cx, |selection, cx| {
                    selection.set_effect(&self.editor, None, cx);
                });
            }
            self.effect_picker = None;
            self.input_generation += 1;
            self.source = source;
        }
        cx.notify();
    }
}
