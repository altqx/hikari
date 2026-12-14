use gpui::{SharedString, StatefulInteractiveElement, accesskit};

/// Fluent accessibility builders for common L2/L3 controls (edit box metadata, dock chrome,
/// menus, dialogs, and status indicators).
pub trait ControlA11yExt: StatefulInteractiveElement {
    fn a11y_button(self, label: impl Into<SharedString>) -> Self {
        self.role(accesskit::Role::Button).aria_label(label)
    }

    fn a11y_checkbox(self, label: impl Into<SharedString>, checked: bool) -> Self {
        self.role(accesskit::Role::CheckBox)
            .aria_label(label)
            .aria_toggled(if checked {
                accesskit::Toggled::True
            } else {
                accesskit::Toggled::False
            })
    }

    fn a11y_combobox(
        self,
        label: impl Into<SharedString>,
        value: impl Into<SharedString>,
        expanded: bool,
    ) -> Self {
        self.role(accesskit::Role::ComboBox)
            .aria_label(label)
            .aria_value(value)
            .aria_expanded(expanded)
    }

    fn a11y_text_field(
        self,
        label: impl Into<SharedString>,
        value: impl Into<SharedString>,
        multiline: bool,
    ) -> Self {
        let role = if multiline {
            accesskit::Role::MultilineTextInput
        } else {
            accesskit::Role::TextInput
        };
        self.role(role).aria_label(label).aria_value(value)
    }

    /// AT-SPI and UIA name a `Label` from its value, so the text goes to both.
    fn a11y_static_text(self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        self.role(accesskit::Role::Label)
            .aria_label(label.clone())
            .aria_value(label)
    }

    fn a11y_dialog(self, title: impl Into<SharedString>, modal: bool, alert: bool) -> Self {
        let role = if alert {
            accesskit::Role::AlertDialog
        } else {
            accesskit::Role::Dialog
        };
        let this = self.role(role).aria_label(title);
        if modal {
            this.a11y_synthetic_children(|builder| {
                builder.parent_node().set_modal();
            })
        } else {
            this
        }
    }

    fn a11y_menu_bar(self, label: impl Into<SharedString>) -> Self {
        self.role(accesskit::Role::MenuBar).aria_label(label)
    }

    fn a11y_menu(self, label: impl Into<SharedString>) -> Self {
        self.role(accesskit::Role::Menu).aria_label(label)
    }

    fn a11y_menu_item(
        self,
        label: impl Into<SharedString>,
        shortcut: Option<SharedString>,
        checked: Option<bool>,
        disabled: bool,
    ) -> Self {
        let role = if checked.is_some() {
            accesskit::Role::MenuItemCheckBox
        } else {
            accesskit::Role::MenuItem
        };
        let mut this = self.role(role).aria_label(label);
        if let Some(shortcut) = shortcut {
            this = this.aria_keyshortcuts(shortcut);
        }
        if let Some(is_checked) = checked {
            this = this.aria_toggled(if is_checked {
                accesskit::Toggled::True
            } else {
                accesskit::Toggled::False
            });
        }
        if disabled {
            this = this.a11y_synthetic_children(|builder| {
                builder.parent_node().set_disabled();
            });
        }
        this
    }
}

impl<T: StatefulInteractiveElement> ControlA11yExt for T {}
