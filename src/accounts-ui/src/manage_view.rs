use std::borrow::Cow;
use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyView, App, AppContext as _, Bounds, Context, Entity, FontWeight, IntoElement, ObjectFit,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, StyledImage as _, Subscription,
    Task, Window, canvas, div, img, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_accounts::{AccountStatus, DeleteTokenResponse};
use hikari_shell::controls::{Button, ControlColours, LinkButton, TextField, rgba};
use hikari_shell::{
    FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nHandle,
    LocaleDirectionExt as _, SaveFileRequest, SettingsPageId, SettingsPageMeta,
    SettingsPageRegistration, SettingsPageState, SettingsSectionMeta, active_theme, colour_to_rgba,
};
use hikari_theme::ThemeMetrics;

use crate::{
    AccountController, PRIVACY_POLICY_URL, account_controller, push_error_toast, push_info_toast,
    tr, tr_args,
};

/// Settings page identifier for Settings › Account.
pub const ACCOUNT_SETTINGS_PAGE_ID: &str = "account";
pub const ACCOUNT_PROFILE_SECTION_ID: &str = "account.profile";
pub const ACCOUNT_GIT_SITES_SECTION_ID: &str = "account.git_sites";
pub const ACCOUNT_PRIVACY_SECTION_ID: &str = "account.privacy";
const ACCOUNT_SETTINGS_ORDER: u16 = 1150;
const SECTION_GAP: f32 = 20.0;
const GAP: f32 = 12.0;
const CARD_PAD: f32 = 12.0;
const AVATAR_LARGE_PX: f32 = 40.0;

/// Settings › Account registration consumed by `SettingsPageRegistry`.
pub struct AccountSettingsPageRegistration;

impl SettingsPageRegistration for AccountSettingsPageRegistration {
    fn meta(&self) -> SettingsPageMeta {
        SettingsPageMeta {
            id: SettingsPageId::new(ACCOUNT_SETTINGS_PAGE_ID),
            title_ftl: Cow::Borrowed("accounts-settings-title"),
            icon: Some(Cow::Borrowed("account")),
            order: ACCOUNT_SETTINGS_ORDER,
            supports_project_tab: false,
            sections: vec![
                SettingsSectionMeta {
                    id: Cow::Borrowed(ACCOUNT_PROFILE_SECTION_ID),
                    title_ftl: Cow::Borrowed("accounts-settings-section-profile"),
                    literal_title: None,
                    keywords_ftl: Some(Cow::Borrowed("accounts-settings-keywords")),
                    project: false,
                    setting_ids: Vec::new(),
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed(ACCOUNT_GIT_SITES_SECTION_ID),
                    title_ftl: Cow::Borrowed("source-control-accounts-sites"),
                    literal_title: None,
                    keywords_ftl: Some(Cow::Borrowed("source-control-accounts-keywords")),
                    project: false,
                    setting_ids: Vec::new(),
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed(ACCOUNT_PRIVACY_SECTION_ID),
                    title_ftl: Cow::Borrowed("accounts-settings-section-privacy"),
                    literal_title: None,
                    keywords_ftl: Some(Cow::Borrowed("accounts-settings-keywords")),
                    project: false,
                    setting_ids: Vec::new(),
                },
            ],
        }
    }

    fn build(
        &self,
        state: Entity<SettingsPageState>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyView {
        cx.new(|cx| ManageAccountView::new(state, window, cx))
            .into()
    }
}

enum DeleteState {
    Idle,
    RequestingToken,
    Confirming {
        token: DeleteTokenResponse,
        input: Entity<InputState>,
        typed: String,
    },
    Deleting,
}

/// Settings › Account page displaying profile, Git sites, extension slots, privacy disclosure, export, and delete.
pub struct ManageAccountView {
    state: Entity<SettingsPageState>,
    page_bounds: Rc<Cell<Bounds<Pixels>>>,
    controller: Option<Entity<AccountController>>,
    exporting: bool,
    export_notice: Option<SharedString>,
    export_error: Option<SharedString>,
    delete_state: DeleteState,
    delete_error: Option<SharedString>,
    sync_section_view: Option<AnyView>,
    github_clone_section_view: Option<AnyView>,
    git_sites_section_view: Option<AnyView>,
    _export_task: Option<Task<()>>,
    _delete_task: Option<Task<()>>,
    _input_sub: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl ManageAccountView {
    pub fn new(
        state: Entity<SettingsPageState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controller = account_controller(cx);
        let mut subscriptions = Vec::new();
        let mut sync_section_view = None;
        let mut github_clone_section_view = None;
        let mut git_sites_section_view = None;

        if let Some(ctrl) = &controller {
            subscriptions.push(cx.observe(ctrl, |this, entity, cx| {
                if !entity.read(cx).state().is_signed_in() {
                    this.exporting = false;
                    this.delete_state = DeleteState::Idle;
                    this.delete_error = None;
                    this._export_task = None;
                    this._delete_task = None;
                    this._input_sub = None;
                }
                cx.notify();
            }));
            let exts = ctrl.read(cx).extensions().clone();
            if let Some(builder) = exts.sync_section_builder {
                sync_section_view = Some(builder(window, cx));
            }
            if let Some(builder) = exts.github_clone_section_builder {
                github_clone_section_view = Some(builder(window, cx));
            }
            if let Some(builder) = exts.git_sites_section_builder {
                git_sites_section_view = Some(builder(window, cx));
            }
        }

        Self {
            state,
            page_bounds: Rc::new(Cell::new(Bounds::default())),
            controller,
            exporting: false,
            export_notice: None,
            export_error: None,
            delete_state: DeleteState::Idle,
            delete_error: None,
            sync_section_view,
            github_clone_section_view,
            git_sites_section_view,
            _export_task: None,
            _delete_task: None,
            _input_sub: None,
            _subscriptions: subscriptions,
        }
    }

    fn ensure_extension_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ctrl) = self.controller.clone() else {
            return;
        };
        let exts = ctrl.read(cx).extensions().clone();
        if self.sync_section_view.is_none()
            && let Some(builder) = exts.sync_section_builder
        {
            self.sync_section_view = Some(builder(window, cx));
        }
        if self.github_clone_section_view.is_none()
            && let Some(builder) = exts.github_clone_section_builder
        {
            self.github_clone_section_view = Some(builder(window, cx));
        }
        if self.git_sites_section_view.is_none()
            && let Some(builder) = exts.git_sites_section_builder
        {
            self.git_sites_section_view = Some(builder(window, cx));
        }
    }

    fn start_download_data(&mut self, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        let Some(controller) = self.controller.clone() else {
            return;
        };
        self.exporting = true;
        self.export_notice = None;
        self.export_error = None;
        cx.notify();

        let fetch = controller.update(cx, |c, cx| c.download_export(cx));
        self._export_task = Some(cx.spawn(async move |this, cx| {
            let result = fetch.await;
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                match result {
                    Ok(bytes) => {
                        this.save_exported_bytes(bytes, cx);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.export_error = Some(msg.clone().into());
                        push_error_toast("accounts-download-failed", &msg, cx);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn save_exported_bytes(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let Some(dialogs) = cx.try_global::<FileDialogService>() else {
            return;
        };
        let backend = Arc::clone(dialogs.backend());
        let prompt = tr(cx, "accounts-download-dialog-title");
        let request = SaveFileRequest {
            role: FileDialogRole::Export,
            prompt_ftl: Cow::Borrowed("accounts-download-dialog-title"),
            filters: vec![FileFilter::new("accounts-download-filter-json", ["json"])],
            suggested_name: Some("hikarisub-account-export.json".to_owned()),
            default_extension: Some("json".to_owned()),
            initial_dir: None,
        };
        let weak = cx.entity().downgrade();
        backend.save_file(
            request,
            PathBuf::new(),
            prompt,
            cx,
            Box::new(move |outcome, cx| {
                let FileDialogOutcome::Selected(paths) = outcome else {
                    return;
                };
                let Some(path) = paths.first() else {
                    return;
                };
                match fs::write(path, &bytes) {
                    Ok(()) => {
                        let saved_msg = tr(cx, "accounts-download-saved");
                        push_info_toast(
                            "accounts-download-saved",
                            path.to_string_lossy().into_owned(),
                            cx,
                        );
                        let _ = weak.update(cx, |this, cx| {
                            this.export_notice = Some(saved_msg);
                            this.export_error = None;
                            cx.notify();
                        });
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        push_error_toast("accounts-download-failed", &msg, cx);
                        let _ = weak.update(cx, |this, cx| {
                            this.export_error = Some(msg.into());
                            cx.notify();
                        });
                    }
                }
            }),
        );
    }

    fn begin_delete_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.delete_state, DeleteState::Idle) {
            return;
        }
        let Some(controller) = self.controller.clone() else {
            return;
        };
        self.delete_state = DeleteState::RequestingToken;
        self.delete_error = None;
        cx.notify();

        let task = controller.update(cx, |c, cx| c.request_delete_token(cx));
        let window_handle = window.window_handle();
        self._delete_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = window_handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| match result {
                    Ok(token) => {
                        let placeholder = tr(cx, "accounts-delete-confirm-placeholder").to_string();
                        let input =
                            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                        this._input_sub = Some(cx.subscribe_in(
                            &input,
                            window,
                            |this, state, event: &InputEvent, _, cx| {
                                if matches!(event, InputEvent::Change)
                                    && let DeleteState::Confirming { typed, .. } =
                                        &mut this.delete_state
                                {
                                    *typed = state.read(cx).value().to_string();
                                    cx.notify();
                                }
                            },
                        ));
                        this.delete_state = DeleteState::Confirming {
                            token,
                            input,
                            typed: String::new(),
                        };
                        cx.notify();
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.delete_state = DeleteState::Idle;
                        this.delete_error = Some(msg.clone().into());
                        push_error_toast("accounts-delete-failed", &msg, cx);
                        cx.notify();
                    }
                });
            });
        }));
    }

    fn cancel_delete_account(&mut self, cx: &mut Context<Self>) {
        self.delete_state = DeleteState::Idle;
        self.delete_error = None;
        self._input_sub = None;
        cx.notify();
    }

    fn execute_delete_account(&mut self, cx: &mut Context<Self>) {
        let Some(controller) = self.controller.clone() else {
            return;
        };
        let (delete_token, confirm_handle) = match &self.delete_state {
            DeleteState::Confirming { token, typed, .. }
                if handle_matches(typed, &token.confirm_handle) =>
            {
                (token.delete_token.clone(), token.confirm_handle.clone())
            }
            _ => return,
        };
        self.delete_state = DeleteState::Deleting;
        self.delete_error = None;
        self._input_sub = None;
        cx.notify();

        let task = controller.update(cx, |c, cx| {
            c.confirm_delete_account(delete_token, confirm_handle, cx)
        });
        self._delete_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.delete_state = DeleteState::Idle;
                match result {
                    Ok(()) => {
                        push_info_toast("accounts-deleted-notice", String::new(), cx);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.delete_error = Some(msg.clone().into());
                        push_error_toast("accounts-delete-failed", &msg, cx);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn render_account_card(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let c = ControlColours::active(cx);
        let dir = cx.global::<I18nHandle>().0.read(cx).direction();
        let Some(controller) = self.controller.clone() else {
            return div();
        };
        let status = controller.read(cx).status().clone();

        let card = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(CARD_PAD))
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(rgba(c.line))
            .bg(rgba(c.raised));

        match status {
            AccountStatus::SignedOut => {
                let ctrl = controller.clone();
                card.child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(tr(cx, "accounts-signed-out-description")),
                )
                .child(
                    div().flex().flex_row_for(dir).child(
                        Button::new(
                            "account-page-sign-in",
                            tr(cx, "accounts-sign-in-with-github"),
                        )
                        .icon("account")
                        .primary()
                        .on_click(move |_, _, cx| {
                            ctrl.update(cx, |c, cx| c.start_sign_in(cx));
                        }),
                    ),
                )
            }
            AccountStatus::SigningIn { .. } => {
                let ctrl_reopen = controller.clone();
                let ctrl_cancel = controller.clone();
                card.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr(cx, "accounts-signing-in")),
                )
                .child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(tr(cx, "accounts-signing-in-detail")),
                )
                .child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            Button::new(
                                "account-page-open-browser",
                                tr(cx, "accounts-open-browser-again"),
                            )
                            .on_click(move |_, _, cx| {
                                if let Some(url) = ctrl_reopen.read(cx).authorize_url() {
                                    cx.open_url(&url);
                                }
                            }),
                        )
                        .child(
                            Button::new(
                                "account-page-cancel-sign-in",
                                tr(cx, "accounts-cancel-sign-in"),
                            )
                            .on_click(move |_, _, cx| {
                                ctrl_cancel.update(cx, |c, cx| c.cancel_sign_in(cx));
                            }),
                        ),
                )
            }
            AccountStatus::SignedIn(profile) => {
                let roles = active_theme(cx).roles;
                let avatar_image = controller.update(cx, |c, cx| {
                    c.avatar_image(AVATAR_LARGE_PX, window.scale_factor(), cx)
                });
                let initials: SharedString = profile.initials().into();
                let name_text: SharedString = profile.best_name().to_owned().into();
                let handle_text: SharedString = format!("@{}", profile.github_login).into();

                let avatar = if let Some(image) = avatar_image {
                    div()
                        .size(px(AVATAR_LARGE_PX))
                        .rounded_full()
                        .overflow_hidden()
                        .flex_none()
                        .child(
                            img(image)
                                .size(px(AVATAR_LARGE_PX))
                                .rounded_full()
                                .object_fit(ObjectFit::Cover),
                        )
                } else {
                    div()
                        .size(px(AVATAR_LARGE_PX))
                        .rounded_full()
                        .flex_none()
                        .bg(colour_to_rgba(roles.accent()))
                        .text_color(colour_to_rgba(roles.on_accent()))
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(initials)
                };

                let ctrl = controller.clone();
                card.child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .gap(px(12.0))
                        .child(avatar)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(name_text),
                                )
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_color(rgba(c.muted))
                                        .child(handle_text),
                                ),
                        )
                        .child(
                            Button::new("account-page-sign-out", tr(cx, "accounts-menu-sign-out"))
                                .on_click(move |_, _, cx| {
                                    ctrl.update(cx, |c, cx| c.sign_out(cx));
                                }),
                        ),
                )
            }
        }
    }

    fn render_privacy_and_data(&self, cx: &mut Context<Self>) -> gpui::Div {
        let c = ControlColours::active(cx);
        let roles = active_theme(cx).roles;
        let dir = cx.global::<I18nHandle>().0.read(cx).direction();
        let is_signed_in = self
            .controller
            .as_ref()
            .is_some_and(|ctrl| ctrl.read(cx).state().is_signed_in());

        let disclosure = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(CARD_PAD))
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(rgba(c.line))
            .bg(rgba(c.raised))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(cx, "accounts-privacy-heading")),
            )
            .child(
                div()
                    .text_color(rgba(c.muted))
                    .child(tr(cx, "accounts-privacy-disclosure")),
            )
            .child(
                div().flex().flex_row_for(dir).child(
                    LinkButton::new("account-privacy-link", tr(cx, "accounts-privacy-link"))
                        .on_click(|_, _, cx| cx.open_url(PRIVACY_POLICY_URL)),
                ),
            );

        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(cx, "accounts-settings-section-privacy")),
            )
            .child(disclosure);

        if is_signed_in {
            let download_label = if self.exporting {
                tr(cx, "accounts-downloading-data")
            } else {
                tr(cx, "accounts-download-data")
            };
            let delete_busy = matches!(
                self.delete_state,
                DeleteState::RequestingToken | DeleteState::Deleting
            );
            let delete_label = match self.delete_state {
                DeleteState::RequestingToken => tr(cx, "accounts-delete-preparing"),
                DeleteState::Deleting => tr(cx, "accounts-delete-deleting"),
                _ => tr(cx, "accounts-delete-account"),
            };

            let actions = div()
                .flex()
                .flex_row_for(dir)
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    Button::new("account-download-data", download_label)
                        .disabled(self.exporting)
                        .on_click(cx.listener(|this, _, _, cx| this.start_download_data(cx))),
                )
                .child(
                    Button::new("account-delete-button", delete_label)
                        .danger()
                        .disabled(
                            delete_busy
                                || matches!(self.delete_state, DeleteState::Confirming { .. }),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.begin_delete_account(window, cx);
                        })),
                );
            section = section.child(actions);

            if let Some(notice) = &self.export_notice {
                section = section.child(div().text_color(rgba(c.muted)).child(notice.clone()));
            }
            if let Some(err) = &self.export_error {
                section = section.child(
                    div()
                        .text_color(colour_to_rgba(roles.danger()))
                        .child(err.clone()),
                );
            }
            if let Some(err) = &self.delete_error {
                section = section.child(
                    div()
                        .text_color(colour_to_rgba(roles.danger()))
                        .child(err.clone()),
                );
            }

            if let DeleteState::Confirming {
                token,
                input,
                typed,
            } = &self.delete_state
            {
                let expected = format!("@{}", token.confirm_handle);
                let prompt = tr_args(
                    cx,
                    "accounts-delete-confirm-prompt",
                    [("handle", expected.as_str().into())],
                );
                let matched = handle_matches(typed, &token.confirm_handle);
                section = section.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(CARD_PAD))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .border_1()
                        .border_color(colour_to_rgba(roles.danger()))
                        .bg(rgba(c.raised))
                        .child(div().text_color(rgba(c.text)).child(prompt))
                        .child(TextField::new("account-delete-confirm-input", input))
                        .child(
                            div()
                                .flex()
                                .flex_row_for(dir)
                                .gap(px(8.0))
                                .child(
                                    Button::new(
                                        "account-delete-confirm",
                                        tr(cx, "accounts-delete-confirm-button"),
                                    )
                                    .danger()
                                    .disabled(!matched)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.execute_delete_account(cx);
                                        },
                                    )),
                                )
                                .child(
                                    Button::new(
                                        "account-delete-cancel",
                                        tr(cx, "accounts-delete-cancel"),
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.cancel_delete_account(cx);
                                        },
                                    )),
                                ),
                        ),
                );
            }
        }

        section
    }
    fn render_profile_section(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .w_full()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(cx, "accounts-settings-section-profile")),
            )
            .child(self.render_account_card(window, cx))
            .when_some(self.sync_section_view.clone(), |col, view| col.child(view))
            .when_some(self.github_clone_section_view.clone(), |col, view| {
                col.child(view)
            })
    }

    fn render_git_sites_section(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w_full()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(cx, "source-control-accounts-sites")),
            )
            .when_some(self.git_sites_section_view.clone(), |col, view| {
                col.child(view)
            })
    }
}

impl Render for ManageAccountView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_extension_views(window, cx);
        let c = ControlColours::active(cx);
        let page_bounds = Rc::clone(&self.page_bounds);
        let section_tops = Rc::clone(&self.state.read(cx).section_tops);
        let track_page = {
            let bounds = Rc::clone(&page_bounds);
            canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {})
                .absolute()
                .size_full()
        };
        let track_section = |id: &'static str, section: gpui::Div| {
            let page = Rc::clone(&page_bounds);
            let tops = Rc::clone(&section_tops);
            section.relative().child(
                canvas(
                    move |at, _, _| {
                        let below = at.top() - page.get().top();
                        tops.borrow_mut().insert(Cow::Borrowed(id), below);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
        };

        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(SECTION_GAP))
            .w_full()
            .text_color(rgba(c.text))
            .child(track_page)
            .child(track_section(
                ACCOUNT_PROFILE_SECTION_ID,
                self.render_profile_section(window, cx),
            ))
            .child(track_section(
                ACCOUNT_GIT_SITES_SECTION_ID,
                self.render_git_sites_section(cx),
            ))
            .child(track_section(
                ACCOUNT_PRIVACY_SECTION_ID,
                self.render_privacy_and_data(cx),
            ))
    }
}

fn handle_matches(typed: &str, expected_login: &str) -> bool {
    let cleaned = typed.trim().strip_prefix('@').unwrap_or(typed.trim());
    !expected_login.is_empty() && cleaned == expected_login
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, size};
    use hikari_shell::{I18nEntity, ensure_theme_initialized};

    use super::*;

    #[gpui::test]
    fn account_page_orders_three_sections_and_records_section_tops(cx: &mut TestAppContext) {
        let meta = AccountSettingsPageRegistration.meta();
        assert_eq!(meta.id.as_str(), ACCOUNT_SETTINGS_PAGE_ID);
        let section_ids: Vec<&str> = meta.sections.iter().map(|s| s.id.as_ref()).collect();
        assert_eq!(
            section_ids,
            [
                ACCOUNT_PROFILE_SECTION_ID,
                ACCOUNT_GIT_SITES_SECTION_ID,
                ACCOUNT_PRIVACY_SECTION_ID,
            ]
        );
        assert_eq!(
            meta.sections[1].title_ftl.as_ref(),
            "source-control-accounts-sites"
        );
        assert_eq!(
            meta.sections[1].keywords_ftl.as_deref(),
            Some("source-control-accounts-keywords")
        );

        let state = cx.update(|cx| {
            ensure_theme_initialized(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.new(|_| SettingsPageState::default())
        });

        let state_for_window = state.clone();
        let (_, vcx) = cx.add_window_view(move |window, cx| {
            ManageAccountView::new(state_for_window, window, cx)
        });
        vcx.simulate_resize(size(px(800.0), px(700.0)));
        vcx.run_until_parked();

        vcx.update(|_, cx| {
            let tops = state.read(cx).section_tops.borrow();
            let profile_top = *tops.get(ACCOUNT_PROFILE_SECTION_ID).expect("profile top");
            let git_sites_top = *tops
                .get(ACCOUNT_GIT_SITES_SECTION_ID)
                .expect("git_sites top");
            let privacy_top = *tops.get(ACCOUNT_PRIVACY_SECTION_ID).expect("privacy top");
            assert_eq!(profile_top, px(0.0));
            assert!(git_sites_top > profile_top);
            assert!(privacy_top > git_sites_top);
        });
    }
}
