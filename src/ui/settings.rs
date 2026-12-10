//! Settings pages and broker management for the explorer.

use std::{rc::Rc, sync::Arc};

use super::{ConnectionStatus, ConnectionTestStatus, Explorer, connection_label, messages::LocalizedError};
use crate::{
    appearance::{self, Appearance, AppearanceMode, ReduceMotion},
    config::{self, ConnectionConfig, ConnectionField, SavedConnections, TopicSubscription},
    error::config::ConfigError,
    mqtt::{self, Qos},
};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::base::{Link, Radio};
use gpui_kit::component::{
    ActiveTheme, AxisExt, Disableable, FocusTrapElement, Icon, IconName, Sizable, StyledExt, Theme, ThemeColor, ThemeConfig, ThemeMode,
    ThemeRegistry, WindowExt,
    button::{Button, ButtonVariant, ButtonVariants},
    checkbox::Checkbox,
    collapsible::Collapsible,
    dialog::Confirm,
    input::{Input, InputGroup, InputState, NumberInput},
    label::Label,
    menu::{DropdownMenu, PopupMenuItem},
    notification::Notification,
    select::Select,
    setting::{SelectIndex, SettingGroup, SettingItem, SettingPage, Settings},
    switch::Switch,
    tag::Tag,
    tooltip::Tooltip,
};
use gpui_kit::{
    AnyElement, App, Asset, AvailableSpace, Bounds, Context, Div, Element, ElementId, Entity, GlobalElementId, ImageCacheError,
    InspectorElementId, IntoElement, LayoutId, MouseButton, ObjectFit, Orientation, Pixels, RenderImage, Role, SharedString, Stateful,
    Style, StyledImage, TestSupportExt, WeakEntity, Window, div, img, prelude::*, px, relative, rems, size,
};

const ABOUT_LOGO_SIZE_REM: f32 = 6.;

struct AboutLogo;

impl AboutLogo {
    fn pixel_size(rem_size: Pixels, scale_factor: f32) -> u32 {
        f32::from(rem_size * ABOUT_LOGO_SIZE_REM * scale_factor).ceil().max(1.) as u32
    }
}

impl Asset for AboutLogo {
    type Source = u32;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    #[expect(clippy::manual_async_fn, reason = "Asset futures must not capture the non-Send App reference.")]
    fn load(side: Self::Source, _: &mut App) -> impl std::future::Future<Output = Self::Output> + Send + 'static {
        async move {
            let mut source =
                image::load_from_memory_with_format(include_bytes!("../../data/logo.png"), image::ImageFormat::Png)?.to_rgba32f();
            // Filter premultiplied alpha so transparent pixels cannot darken the logo's edges.
            for pixel in source.pixels_mut() {
                let alpha = pixel.0[3];
                for channel in &mut pixel.0[..3] {
                    *channel *= alpha;
                }
            }
            let mut resized = image::imageops::resize(&source, side, side, image::imageops::FilterType::Lanczos3);
            for pixel in resized.pixels_mut() {
                let alpha = pixel.0[3];
                if alpha > 0. {
                    for channel in &mut pixel.0[..3] {
                        *channel = (*channel / alpha).clamp(0., 1.);
                    }
                    pixel.0[3] = alpha.min(1.);
                } else {
                    pixel.0 = [0.; 4];
                }
            }
            let mut bgra = image::DynamicImage::ImageRgba32F(resized).to_rgba8();
            // GPUI's render images use BGRA, with straight alpha.
            for pixel in bgra.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Ok(Arc::new(RenderImage::new(vec![image::Frame::new(bgra)])))
        }
    }
}

// The native header's title row shrink-wraps its suffix. A large preferred width with a zero
// minimum lets that row fill the page without overflowing or replacing its full-width divider.
struct HeaderSpacer;

impl Element for HeaderSpacer {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style {
            flex_grow: 1.,
            ..Style::default()
        };
        style.min_size.width = px(0.).into();
        let layout = window.request_measured_layout(style, |known, available, window, _| {
            let width = known.width.unwrap_or_else(|| match available.width {
                AvailableSpace::MinContent => px(0.),
                AvailableSpace::MaxContent => window.viewport_size().width,
                AvailableSpace::Definite(width) => width.max(px(0.)),
            });
            size(width, known.height.unwrap_or(px(0.)))
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

impl Explorer {
    pub(super) fn select_connection(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = self.saved_connections.connections.get(index).cloned() else {
            return;
        };
        let connections = SavedConnections {
            connections: self.saved_connections.connections.clone(),
            selected: Some(index),
        };
        if let Err(error) = config::save_connections(&connections) {
            self.error = Some(error.localized_message());
            cx.notify();
            return;
        }
        self.saved_connections = connections;
        self.editing = Some(index);
        self.connection_form_open = false;
        self.start_connection(config, window, cx);
    }

    pub(super) fn open_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pause_config_watch();
        if !self.show_config {
            self.settings_generation += 1;
            self.settings_page_ix = 0;
            self.inline_payload_max_chars.update(cx, |input, cx| {
                input.set_value(Appearance::inline_payload_max_chars(cx).to_string(), window, cx);
            });
            self.restore_focus = window.focused(cx);
            if let Some(config) = self
                .editing
                .and_then(|index| self.saved_connections.connections.get(index))
                .cloned()
            {
                self.set_form(&config, window, cx);
            }
        }
        self.show_config = true;
        self.connection_form_open = self.saved_connections.connections.is_empty();
        self.field_error = None;
        if self.connection_form_open {
            self.new_connection(window, cx);
        } else {
            self.settings_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn select_settings_page(&mut self, page_ix: usize, cx: &mut Context<Self>) {
        if self.settings_page_ix == page_ix {
            return;
        }
        if page_ix == 1
            && let Err(error) = appearance::load_custom_themes(cx)
        {
            tracing::warn!(error_code = error.code(), diagnostic = ?error, "appearance.custom_themes.load_failed");
        }
        self.settings_page_ix = page_ix;
        self.settings_generation += 1;
        cx.notify();
    }

    pub(super) fn escape_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_config && self.connection_form_open && self.editing.is_none() {
            self.back_to_connections(window, cx);
        } else {
            self.cancel_connection(window, cx);
        }
    }

    fn back_to_connections(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.connection_form_open = false;
        self.topic_editor_open = false;
        self.topic_editor_restore_focus = None;
        self.field_error = None;
        self.error = None;
        self.settings_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn cancel_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.show_config {
            cx.propagate();
            return;
        }
        self.topic_editor_open = false;
        self.topic_editor_restore_focus = None;
        self.show_config = false;
        self.resume_config_watch(window, cx);
        self.field_error = None;
        if let Some(handle) = self.restore_focus.take() {
            handle.focus(window, cx);
        } else {
            self.focus_topics(window, cx);
        }
        cx.notify();
    }

    fn invalid_field(&mut self, field: ConnectionField, message: String, window: &mut Window, cx: &mut Context<Self>) {
        self.field_error = Some((field, message));
        if field == ConnectionField::Topics {
            self.topics_open = true;
            self.topic_editor_open = true;
        }
        let input = match field {
            ConnectionField::Name => &self.name,
            ConnectionField::Host => &self.host,
            ConnectionField::Port => &self.port,
            ConnectionField::ClientId => &self.client_id,
            ConnectionField::Topics => &self.topic_input,
            ConnectionField::Username => &self.username,
        };
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(super) fn connect_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.persist_form(true, window, cx);
    }

    fn test_connection_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.field_error = None;
        self.connection_test_revision = self.connection_test_revision.wrapping_add(1);
        let revision = self.connection_test_revision;
        let config = match self.connection_config_from_form(cx) {
            Ok(config) => config,
            Err((field, message)) => {
                self.connection_test = ConnectionTestStatus::Failed;
                self.invalid_field(field, message.clone(), window, cx);
                window.push_notification(Notification::error(message).autohide(true), cx);
                return;
            }
        };
        if let Err(error) = config.validate_broker_connection() {
            let message = error.localized_message();
            self.connection_test = ConnectionTestStatus::Failed;
            self.invalid_field(error.field(), message.clone(), window, cx);
            window.push_notification(Notification::error(message).autohide(true), cx);
            return;
        }
        if config.missing_password() {
            self.connection_test = ConnectionTestStatus::Failed;
            self.password.update(cx, |input, cx| input.focus(window, cx));
            window.push_notification(
                Notification::error("Add a password before testing this connection.").autohide(true),
                cx,
            );
            cx.notify();
            return;
        }
        let receiver = match mqtt::test_connection(config) {
            Ok(receiver) => receiver,
            Err(error) => {
                let message = error.localized_message();
                self.connection_test = ConnectionTestStatus::Failed;
                window.push_notification(Notification::error(message).autohide(true), cx);
                cx.notify();
                return;
            }
        };
        self.connection_test = ConnectionTestStatus::Testing;
        cx.notify();
        cx.spawn_in(window, async move |view, cx| {
            let result = receiver
                .await
                .map(|result| result.map_err(|error| error.localized_message()))
                .unwrap_or_else(|_| Err("The broker test ended unexpectedly.".into()));
            let _ = view.update_in(cx, |view, window, cx| {
                if view.connection_test_revision == revision {
                    let notification = match result {
                        Ok(()) => {
                            view.connection_test = ConnectionTestStatus::Success;
                            Notification::success("Connection successful.").autohide(true)
                        }
                        Err(error) => {
                            view.connection_test = ConnectionTestStatus::Failed;
                            Notification::error(error).autohide(true)
                        }
                    };
                    window.push_notification(notification, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn connection_config_from_form(&self, cx: &App) -> Result<ConnectionConfig, (ConnectionField, String)> {
        let port = self
            .port
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .map_err(|_| (ConnectionField::Port, "Enter a port between 1 and 65535.".into()))?;
        let protocol = self.protocol.read(cx).selected_value().copied();
        Ok(ConnectionConfig {
            name: self.name.read(cx).value().trim().to_owned(),
            host: self.host.read(cx).value().trim().to_owned(),
            port,
            client_id: self.client_id.read(cx).value().trim().to_owned(),
            topics: self.subscription_topics.clone(),
            username: self.username.read(cx).value().to_string(),
            password: self.password.read(cx).value().to_string(),
            tls: matches!(protocol, Some("mqtts://" | "wss://")),
            validate_certificate: self.validate_certificate,
            websocket: matches!(protocol, Some("ws://" | "wss://")),
        })
    }

    fn save_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.persist_form(false, window, cx);
    }

    fn duplicate_connection_name_error(&self, cx: &App) -> Option<&'static str> {
        let value = self.name.read(cx).value();
        let name = value.trim();
        (!name.is_empty()
            && self
                .saved_connections
                .connections
                .iter()
                .enumerate()
                .any(|(index, connection)| Some(index) != self.editing && connection.name.trim() == name))
        .then_some("This connection name is already in use. Choose a different name.")
    }

    fn persist_form(&mut self, connect: bool, window: &mut Window, cx: &mut Context<Self>) {
        if connect && self.status.is_connecting() {
            return;
        }
        self.field_error = None;
        self.error = None;
        if let Some(error) = self.duplicate_connection_name_error(cx) {
            self.invalid_field(ConnectionField::Name, error.into(), window, cx);
            return;
        }
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.invalid_field(ConnectionField::Name, "Enter a connection name.".into(), window, cx);
            return;
        }
        if self.topic_editor_open {
            self.invalid_field(ConnectionField::Topics, "Add or cancel the topic before saving.".into(), window, cx);
            return;
        }
        let config = match self.connection_config_from_form(cx) {
            Ok(config) => config,
            Err((field, message)) => {
                self.invalid_field(field, message, window, cx);
                return;
            }
        };
        if let Err(error) = config.validate() {
            self.invalid_field(error.field(), error.localized_message(), window, cx);
            return;
        }
        let disconnect_after_save = !connect
            && self.active_config.is_some()
            && self.editing == self.saved_connections.selected
            && self
                .editing
                .and_then(|index| self.saved_connections.connections.get(index))
                .is_some_and(|previous| previous != &config);
        let mut connections = SavedConnections {
            connections: self.saved_connections.connections.clone(),
            selected: self.saved_connections.selected,
        };
        let index = match self
            .editing
            .and_then(|index| connections.connections.get_mut(index).map(|slot| (index, slot)))
        {
            Some((index, slot)) => {
                *slot = config.clone();
                index
            }
            None => {
                connections.connections.push(config.clone());
                connections.connections.len() - 1
            }
        };
        if connect || connections.selected.is_none() {
            connections.selected = Some(index);
        }
        if let Err(error) = config::save_connections(&connections) {
            self.error = Some(error.localized_message());
            cx.notify();
            return;
        }
        self.saved_connections = connections;
        self.editing = Some(index);
        self.connection_form_open = false;
        if connect {
            self.start_connection(config, window, cx);
        } else {
            if disconnect_after_save {
                self.event_task = None;
                self.connection = None;
                self.active_config = None;
                self.status = ConnectionStatus::Disconnected;
                self.clear_topics(window, cx);
            }
            cx.notify();
        }
    }

    fn set_form(&mut self, config: &ConnectionConfig, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |input, cx| input.set_value(config.name.clone(), window, cx));
        self.host.update(cx, |input, cx| input.set_value(config.host.clone(), window, cx));
        self.port
            .update(cx, |input, cx| input.set_value(config.port.to_string(), window, cx));
        self.client_id
            .update(cx, |input, cx| input.set_value(config.client_id.clone(), window, cx));
        self.subscription_topics = config.topics.clone();
        self.topics_open = true;
        self.topic_editor_open = false;
        self.topic_editor_restore_focus = None;
        self.topic_input.update(cx, |input, cx| input.set_value("", window, cx));
        self.topic_qos.update(cx, |state, cx| state.set_selected_value(&"0", window, cx));
        self.username
            .update(cx, |input, cx| input.set_value(config.username.clone(), window, cx));
        self.password.update(cx, |input, cx| {
            input.set_masked(true, window, cx);
            input.set_value(config.password.clone(), window, cx);
        });
        self.validate_certificate = config.validate_certificate;
        self.protocol
            .update(cx, |state, cx| state.set_selected_value(&config.protocol(), window, cx));
        self.field_error = None;
        self.connection_test_revision = self.connection_test_revision.wrapping_add(1);
        self.connection_test = ConnectionTestStatus::NotTested;
        self.error = None;
        self.name.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn begin_topic_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.topics_open = true;
        if !self.topic_editor_open {
            self.topic_editor_restore_focus = window.focused(cx);
            self.topic_input.update(cx, |input, cx| input.set_value("", window, cx));
            self.topic_qos.update(cx, |state, cx| state.set_selected_value(&"0", window, cx));
            self.field_error = None;
        }
        self.topic_editor_open = true;
        self.topic_input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn cancel_topic_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.topic_editor_open = false;
        self.field_error = None;
        if let Some(handle) = self.topic_editor_restore_focus.take() {
            handle.focus(window, cx);
        } else {
            self.username.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    pub(super) fn add_topic_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let subscription = TopicSubscription {
            topic: self.topic_input.read(cx).value().to_string(),
            qos: match self.topic_qos.read(cx).selected_value() {
                Some(&"1") => Qos::AtLeastOnce,
                Some(&"2") => Qos::ExactlyOnce,
                _ => Qos::AtMostOnce,
            },
        };
        if let Err(error) = subscription.validate() {
            self.invalid_field(ConnectionField::Topics, error.localized_message(), window, cx);
            return;
        }
        if self.subscription_topics.iter().any(|saved| saved.topic == subscription.topic) {
            self.invalid_field(
                ConnectionField::Topics,
                "This topic filter is already in the list.".into(),
                window,
                cx,
            );
            return;
        }
        self.subscription_topics.push(subscription);
        self.cancel_topic_edit(window, cx);
    }

    fn remove_subscription_topic(&mut self, topic: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.subscription_topics.retain(|subscription| subscription.topic != topic);
        self.field_error = None;
        if window.last_input_was_keyboard() {
            self.username.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn new_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.connection_form_open = true;
        self.editing = None;
        self.set_form(&ConnectionConfig::default(), window, cx);
    }

    pub(super) fn edit_connection(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let config = self.saved_connections.connections.get(index).cloned();
        if let Some(config) = config {
            self.connection_form_open = true;
            self.editing = Some(index);
            self.set_form(&config, window, cx);
        }
    }

    fn confirm_remove_connection(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = self.saved_connections.connections.get(index) else {
            return;
        };
        let message = SharedString::from(format!("Delete connection \"{}\"?", connection_label(config)));
        let detail = if self.saved_connections.selected == Some(index) && self.active_config.is_some() {
            "This will remove the saved connection, disconnect from the broker, and clear its topics."
        } else {
            "This will remove the saved connection."
        };
        let view = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            dialog
                .title(message.clone())
                .description(detail)
                .confirm()
                .cancel_text("Cancel")
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    _ = view.update(cx, |view, cx| {
                        view.remove_connection_with_save(index, window, cx, config::save_connections);
                    });
                    true
                })
        });
    }

    pub(super) fn remove_connection_with_save(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
        save: impl FnOnce(&SavedConnections) -> Result<(), ConfigError>,
    ) {
        let mut connections = SavedConnections {
            connections: self.saved_connections.connections.clone(),
            selected: self.saved_connections.selected,
        };
        if index >= connections.connections.len() {
            return;
        }
        connections.connections.remove(index);
        connections.selected = match connections.selected {
            Some(selected) if selected == index => (!connections.connections.is_empty()).then_some(0),
            Some(selected) if selected > index => Some(selected - 1),
            selected => selected,
        };
        if let Err(error) = save(&connections) {
            self.error = Some(error.localized_message());
            cx.notify();
            return;
        }
        if self.saved_connections.selected == Some(index) {
            self.dismissed_missing_password_warning = false;
            self.event_task = None;
            self.connection = None;
            self.active_config = None;
            self.status = ConnectionStatus::Disconnected;
            self.clear_topics(window, cx);
        }
        self.saved_connections = connections;
        self.connection_form_open = false;
        self.editing = self.saved_connections.selected;
        self.error = None;
        cx.notify();
    }

    fn setting_input(
        &self,
        id: &'static str,
        label: &'static str,
        input: &Entity<InputState>,
        field: Option<ConnectionField>,
        cx: &App,
    ) -> SettingItem {
        let input = input.clone();
        let error = if field == Some(ConnectionField::Name) {
            self.duplicate_connection_name_error(cx).map(str::to_owned)
        } else {
            None
        }
        .or_else(|| {
            self.field_error
                .as_ref()
                .filter(|(which, _)| Some(*which) == field)
                .map(|(_, message)| message.clone())
        });
        SettingItem::render(move |_, _, cx| Self::connection_input(id, label, &input, error.clone(), cx).px_1().pb_1()).keywords([label])
    }

    fn connection_input(
        id: &'static str,
        label: &'static str,
        input: &Entity<InputState>,
        error: Option<String>,
        cx: &App,
    ) -> impl IntoElement + Styled + use<> {
        div()
            .id(SharedString::from(format!("connection-field:{id}")))
            .test_support()
            .v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .child(div().text_sm().font_medium().child(label))
            .child(
                InputGroup::new(SharedString::from(format!("field:{id}")))
                    .w_full()
                    .invalid(error.is_some())
                    .input(Input::new(input).id(id).aria_label(label).when(id == "password", |control| {
                        let masked = input.read(cx).presentation().is_masked();
                        let action = if masked { "Show password" } else { "Hide password" };
                        let input = input.clone();
                        control.suffix(
                            Button::new("toggle-password")
                                .xsmall()
                                .ghost()
                                .icon(if masked { IconName::Eye } else { IconName::EyeOff })
                                .accessibility_label(action)
                                .tooltip(action)
                                .on_click(move |_, window, cx| {
                                    input.update(cx, |input, cx| input.toggle_masked(window, cx));
                                }),
                        )
                    })),
            )
            .when_some(error, |row, error| {
                row.child(
                    div()
                        .id(SharedString::from(format!("{id}-error")))
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(error.clone())
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(error),
                )
            })
    }

    fn broker_settings(&self, cx: &Context<Self>) -> SettingItem {
        let view = cx.weak_entity();
        let validate_certificate = self.validate_certificate;
        let protocol = self.protocol.clone();
        let host = self.host.clone();
        let port = self.port.clone();
        let field_error = self.field_error.clone();
        SettingItem::render(move |_, _, cx| {
            let tls = matches!(protocol.read(cx).selected_value().copied(), Some("mqtts://" | "wss://"));
            let error_for = |field| {
                field_error
                    .as_ref()
                    .filter(|(which, _)| *which == field)
                    .map(|(_, message)| message.clone())
            };
            div()
                .id("broker-settings")
                .test_support()
                .aria_label("Broker settings")
                .v_flex()
                .w_full()
                .px_1()
                .pb_1()
                .gap_2()
                .child(div().text_sm().font_semibold().child("Broker settings"))
                .child(
                    div()
                        .h_flex()
                        .items_start()
                        .w_full()
                        .gap_2()
                        .child(
                            div()
                                .v_flex()
                                .w_32()
                                .flex_none()
                                .gap_1()
                                .child(div().text_sm().font_medium().child("Protocol"))
                                .child(
                                    Select::new(&protocol)
                                        .id("broker-protocol")
                                        .w_full()
                                        .accessibility_label("Protocol"),
                                ),
                        )
                        .child(div().flex_1().min_w_0().child(Self::connection_input(
                            "host",
                            "Host",
                            &host,
                            error_for(ConnectionField::Host),
                            cx,
                        )))
                        .child(div().w_24().flex_none().child(Self::connection_input(
                            "port",
                            "Port",
                            &port,
                            error_for(ConnectionField::Port),
                            cx,
                        ))),
                )
                .child(
                    Checkbox::new("validate-certificate")
                        .label("Validate certificate")
                        .checked(validate_certificate)
                        .disabled(!tls)
                        .on_change({
                            let view = view.clone();
                            move |checked, _, cx| {
                                _ = view.update(cx, |view, cx| {
                                    view.validate_certificate = *checked;
                                    view.connection_test_revision = view.connection_test_revision.wrapping_add(1);
                                    view.connection_test = ConnectionTestStatus::NotTested;
                                    cx.notify();
                                });
                            }
                        }),
                )
                .when(tls && !validate_certificate, |column| {
                    column.child(
                        div()
                            .id("certificate-validation-warning")
                            .test_support()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Certificate and hostname checks are disabled. Use only with trusted brokers."),
                    )
                })
        })
        .keywords([
            "Broker settings",
            "Protocol",
            "Host",
            "Port",
            "MQTT",
            "TLS",
            "WebSocket",
            "Validate certificate",
        ])
    }

    fn connections_page(&self, cx: &mut Context<Self>) -> SettingPage {
        let view = cx.weak_entity();
        if self.connection_form_open {
            return self.connection_form_page(cx);
        }
        let selected = self.saved_connections.selected;
        let connected = self.status.is_connected();
        let connecting = self.status.is_connecting();
        let mut servers: Vec<_> = self
            .saved_connections
            .connections
            .iter()
            .enumerate()
            .map(|(index, config)| {
                let details = format!("{}{}:{}", config.protocol(), config.host, config.port);
                (index, connection_label(config), details)
            })
            .collect();
        servers.sort_by_cached_key(|(_, name, _)| name.to_lowercase());
        let mut keywords: Vec<_> = servers
            .iter()
            .flat_map(|(_, name, details)| [name.clone(), details.clone()])
            .collect();
        keywords.extend(["servers", "connections", "add", "edit", "delete", "connect"].map(str::to_owned));
        let add_view = view.clone();
        let list = SettingItem::render(move |_, _, cx| {
            div()
                .id("connections-overview")
                .test_support()
                .v_flex()
                .gap_4()
                .when(servers.is_empty(), |list| {
                    list.child(
                        div()
                            .p_4()
                            .rounded_lg()
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_color(cx.theme().muted_foreground)
                            .child("No connections yet. Add a broker to get started."),
                    )
                })
                .children(servers.iter().map(|(index, name, details)| {
                    let index = *index;
                    let current = selected == Some(index);
                    let edit_view = view.clone();
                    let connect_view = view.clone();
                    let delete_view = view.clone();
                    div()
                        .id(SharedString::from(format!("connection-card:{index}")))
                        .test_support()
                        .h_flex()
                        .flex_wrap()
                        .gap_3()
                        .items_center()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().sidebar)
                        .child(
                            div()
                                .id(SharedString::from(format!("connection-icon:{index}")))
                                .test_support()
                                .flex_none()
                                .w_10()
                                .h_10()
                                .rounded_lg()
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().background)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(IconName::Network).text_color(cx.theme().primary)),
                        )
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w(rems(10.))
                                .h_10()
                                .justify_between()
                                .line_height(rems(1.25))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("connection-name:{index}")))
                                        .test_support()
                                        .font_semibold()
                                        .truncate()
                                        .child(name.clone()),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("connection-details:{index}")))
                                        .test_support()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(details.clone()),
                                ),
                        )
                        .when(!current || !connected && !connecting, |card| {
                            card.child(
                                Button::new(SharedString::from(format!("select-connection:{index}")))
                                    .small()
                                    .label(if current { "Reconnect" } else { "Connect" })
                                    .on_click(move |_, window, cx| {
                                        _ = connect_view.update(cx, |view, cx| view.select_connection(index, window, cx));
                                    }),
                            )
                        })
                        .child(
                            Button::new(SharedString::from(format!("edit-connection:{index}")))
                                .small()
                                .outline()
                                .icon(AssetIconName::Pencil)
                                .accessibility_label("Edit connection")
                                .tooltip("Edit connection")
                                .on_click(move |_, window, cx| {
                                    _ = edit_view.update(cx, |view, cx| view.edit_connection(index, window, cx));
                                }),
                        )
                        .child(
                            Button::new(SharedString::from(format!("delete-connection:{index}")))
                                .small()
                                .ghost()
                                .icon(AssetIconName::Trash)
                                .accessibility_label("Delete connection")
                                .tooltip("Delete connection")
                                .on_click(move |_, window, cx| {
                                    _ = delete_view.update(cx, |view, cx| view.confirm_remove_connection(index, window, cx));
                                }),
                        )
                }))
        })
        .keywords(keywords);
        let mut group = SettingGroup::new().item(list);
        if let Some(error) = self.error.clone() {
            group = group.item(
                SettingItem::render(move |_, _, cx| {
                    div()
                        .id("connection-error")
                        .test_support()
                        .role(Role::Alert)
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(error.clone())
                })
                .keywords(["connection", "error"]),
            );
        }
        SettingPage::new("Connections")
            .resettable(false)
            .title_suffix(move |_, _| {
                div()
                    .id("connections-header-actions")
                    .test_support()
                    .h_flex()
                    .min_w_0()
                    .flex_auto()
                    .child(HeaderSpacer)
                    .child(
                        Button::new("new-connection")
                            .small()
                            .primary()
                            .flex_shrink_0()
                            .icon(IconName::Plus)
                            .accessibility_label("Add connection")
                            .tooltip("Add connection")
                            .on_click({
                                let view = add_view.clone();
                                move |_, window, cx| {
                                    _ = view.update(cx, |view, cx| view.new_connection(window, cx));
                                }
                            }),
                    )
            })
            .group(group)
    }

    fn subscription_topics_section(&self, cx: &mut Context<Self>) -> SettingItem {
        let view = cx.weak_entity();
        let topics = self.subscription_topics.clone();
        let open = self.topics_open;
        let editing = self.topic_editor_open;
        let input = self.topic_input.clone();
        let qos = self.topic_qos.clone();
        let error = self
            .field_error
            .as_ref()
            .filter(|(field, _)| *field == ConnectionField::Topics)
            .map(|(_, message)| message.clone());
        SettingItem::render(move |_, _, cx| {
            let mut content = div().v_flex().min_w_0().gap_2();
            if topics.is_empty() {
                content = content.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("No topics. Add a topic filter to subscribe."),
                );
            } else {
                for subscription in &topics {
                    let topic = subscription.topic.clone();
                    let tooltip_topic = topic.clone();
                    let remove_view = view.clone();
                    let remove_topic = topic.clone();
                    content = content.child(
                        div()
                            .id(SharedString::from(format!("subscription:{topic}")))
                            .test_support()
                            .h_flex()
                            .min_w_0()
                            .gap_2()
                            .px_1()
                            .py_1()
                            .text_sm()
                            .child(
                                div()
                                    .id(SharedString::from(format!("topic-filter:{topic}")))
                                    .test_support()
                                    .aria_label(topic.clone())
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .tooltip(move |window, cx| Tooltip::new(tooltip_topic.clone()).build(window, cx))
                                    .child(topic.clone()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("topic-qos:{topic}")))
                                    .test_support()
                                    .aria_label(format!("QoS {}", u8::from(subscription.qos)))
                                    .flex_none()
                                    .child(Tag::secondary().small().child(format!("QoS {}", u8::from(subscription.qos)))),
                            )
                            .child(
                                Button::new(SharedString::from(format!("remove-topic:{topic}")))
                                    .small()
                                    .ghost()
                                    .icon(AssetIconName::Trash)
                                    .accessibility_label(format!("Remove topic {topic}"))
                                    .tooltip("Remove subscription")
                                    .on_click(move |_, window, cx| {
                                        _ = remove_view.update(cx, |view, cx| view.remove_subscription_topic(&remove_topic, window, cx));
                                    }),
                            ),
                    );
                }
            }
            if editing {
                let add_view = view.clone();
                let cancel_view = view.clone();
                content = content.child(
                    div()
                        .id("topic-editor")
                        .test_support()
                        .v_flex()
                        .gap_2()
                        .p_1()
                        .when(!topics.is_empty(), |editor| {
                            editor.border_t_1().border_color(cx.theme().border).pt_3()
                        })
                        .child(
                            div()
                                .h_flex()
                                .items_start()
                                .gap_2()
                                .child(
                                    div()
                                        .id("connection-field:topic-filter")
                                        .test_support()
                                        .v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1()
                                        .child(div().text_sm().font_medium().child("Topic"))
                                        .child(
                                            InputGroup::new("field:topic-filter")
                                                .small()
                                                .w_full()
                                                .invalid(error.is_some())
                                                .input(Input::new(&input).id("topic-filter").aria_label("Topic")),
                                        ),
                                )
                                .child(
                                    div()
                                        .v_flex()
                                        .w_16()
                                        .flex_none()
                                        .gap_1()
                                        .child(div().text_sm().font_medium().child("QoS"))
                                        .child(Select::new(&qos).id("topic-qos").small().w_full().accessibility_label("QoS")),
                                ),
                        )
                        .when_some(error.clone(), |editor, error| {
                            editor.child(
                                div()
                                    .id("topics-error")
                                    .test_support()
                                    .role(Role::Alert)
                                    .aria_label(error.clone())
                                    .text_sm()
                                    .text_color(cx.theme().danger)
                                    .child(error),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    Button::new("cancel-topic")
                                        .small()
                                        .ghost()
                                        .label("Cancel")
                                        .on_click(move |_, window, cx| {
                                            _ = cancel_view.update(cx, |view, cx| view.cancel_topic_edit(window, cx));
                                        }),
                                )
                                .child(Button::new("add-topic").small().label("Add").on_click(move |_, window, cx| {
                                    _ = add_view.update(cx, |view, cx| view.add_topic_from_form(window, cx));
                                })),
                        ),
                );
            }
            let toggle_view = view.clone();
            let add_view = view.clone();
            div().px_1().py_1().child(
                div()
                    .id("subscription-topics")
                    .test_support()
                    .aria_label("Topics")
                    .aria_expanded(open)
                    .w_full()
                    .min_w_0()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius)
                    .p_2()
                    .child(
                        Collapsible::new()
                            .open(open)
                            .gap_2()
                            .w_full()
                            .child(
                                div()
                                    .h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("toggle-topics")
                                            .small()
                                            .ghost()
                                            .flex_none()
                                            .font_semibold()
                                            .icon(if open { IconName::ChevronDown } else { IconName::ChevronRight })
                                            .label("Topics")
                                            .accessibility_label(if open { "Collapse topics" } else { "Expand topics" })
                                            .on_click(move |_, _, cx| {
                                                _ = toggle_view.update(cx, |view, cx| {
                                                    view.topics_open = !view.topics_open;
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(div().flex_1())
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(topics.len().to_string()),
                                    )
                                    .child(
                                        Button::new("begin-add-topic")
                                            .small()
                                            .ghost()
                                            .icon(IconName::Plus)
                                            .accessibility_label("Add topic")
                                            .tooltip("Add topic")
                                            .on_click(move |_, window, cx| {
                                                _ = add_view.update(cx, |view, cx| view.begin_topic_edit(window, cx));
                                            }),
                                    ),
                            )
                            .content(content),
                    ),
            )
        })
        .keywords(["Topics", "subscription", "QoS"])
    }

    fn connection_form_page(&self, cx: &mut Context<Self>) -> SettingPage {
        let editing = self.editing;
        let connecting = self.status.is_connecting();
        let duplicate_name_error = self.duplicate_connection_name_error(cx);
        let testing = matches!(&self.connection_test, ConnectionTestStatus::Testing);
        let test_succeeded = matches!(&self.connection_test, ConnectionTestStatus::Success);
        let test_failed = matches!(&self.connection_test, ConnectionTestStatus::Failed);
        let header_view = cx.weak_entity();
        let header = SettingItem::render(move |_, _, _| {
            div()
                .v_flex()
                .px_1()
                .gap_3()
                .child(Button::new("back-to-connections").small().ghost().label("← Connections").on_click({
                    let view = header_view.clone();
                    move |_, window, cx| {
                        _ = view.update(cx, |view, cx| view.back_to_connections(window, cx));
                    }
                }))
                .child(
                    div()
                        .text_lg()
                        .font_semibold()
                        .child(if editing.is_some() { "Edit connection" } else { "New connection" }),
                )
        })
        .keywords(["connection", "server", "edit", "new"]);
        let actions_view = cx.weak_entity();
        let actions = SettingItem::render(move |_, _, _| {
            let test_button = Button::new("test-connection")
                .small()
                .label("Test")
                .accessibility_label(if test_succeeded {
                    "Test connection: successful"
                } else if test_failed {
                    "Test connection: failed"
                } else {
                    "Test connection"
                })
                .loading(testing)
                .disabled(testing)
                .when(test_succeeded, |button| button.success())
                .when(test_failed, |button| button.danger())
                .on_click({
                    let view = actions_view.clone();
                    move |_, window, cx| {
                        _ = view.update(cx, |view, cx| view.test_connection_from_form(window, cx));
                    }
                });
            let row = div()
                .id("connection-form-actions")
                .test_support()
                .h_flex()
                .w_full()
                .justify_end()
                .flex_wrap()
                .p_1()
                .gap_2()
                .child(test_button)
                .child(
                    Button::new("save-connection")
                        .small()
                        .label("Save")
                        .disabled(duplicate_name_error.is_some())
                        .on_click({
                            let view = actions_view.clone();
                            move |_, window, cx| {
                                _ = view.update(cx, |view, cx| view.save_from_form(window, cx));
                            }
                        }),
                )
                .child(
                    Button::new("connect")
                        .small()
                        .primary()
                        .label("Save & connect")
                        .loading(connecting)
                        .disabled(connecting || duplicate_name_error.is_some())
                        .on_click({
                            let view = actions_view.clone();
                            move |_, window, cx| {
                                _ = view.update(cx, |view, cx| view.connect_from_form(window, cx));
                            }
                        }),
                );
            row
        })
        .keywords(["test", "save", "connect"]);
        let mut group = SettingGroup::new().gap_1().item(header).items([
            self.setting_input("name", "Connection name", &self.name, Some(ConnectionField::Name), cx),
            self.broker_settings(cx),
            self.setting_input("client-id", "Client ID", &self.client_id, Some(ConnectionField::ClientId), cx),
            self.setting_input("username", "Username", &self.username, Some(ConnectionField::Username), cx),
            self.setting_input("password", "Password", &self.password, None, cx),
            self.subscription_topics_section(cx),
        ]);
        if let Some(error) = self.error.clone() {
            group = group.item(
                SettingItem::render(move |_, _, cx| {
                    div()
                        .id("connection-error")
                        .test_support()
                        .role(Role::Alert)
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(error.clone())
                })
                .keywords(["connection", "error"]),
            );
        }
        SettingPage::new("Connections")
            .default_open(true)
            .resettable(false)
            .group(group.item(actions))
    }

    fn appearance_page(&self, cx: &mut Context<Self>) -> SettingPage {
        let view = cx.weak_entity();
        let mode_group = SettingGroup::new().item(
            SettingItem::render(move |_, _, cx| {
                div()
                    .v_flex()
                    .gap_3()
                    .child(Self::appearance_heading(
                        "Appearance mode",
                        "Choose a light or dark appearance, or follow your system.",
                        cx,
                    ))
                    .child(Self::appearance_mode_choices(view.clone(), cx))
            })
            .keywords(["mode", "system", "appearance"]),
        );
        let view = cx.weak_entity();
        let reduce_motion = SettingItem::render(move |options, _, cx| {
            Self::appearance_setting(
                "reduce-motion",
                "Reduce motion",
                match Appearance::reduce_motion(cx) {
                    ReduceMotion::System => "Follow your system’s reduced-motion preference.",
                    ReduceMotion::On => "Disable topic and payload change animations to reduce rendering load.",
                    ReduceMotion::Off => "Animate topic and payload changes, regardless of the system preference.",
                },
                Self::reduce_motion_menu(view.clone(), cx),
                options.layout().is_vertical(),
                cx,
            )
        })
        .keywords(["motion", "animation", "performance", "appearance"]);
        let view = cx.weak_entity();
        let mut group = SettingGroup::new().item(
            SettingItem::render(move |options, _, cx| {
                let view = view.clone();
                Self::appearance_setting(
                    "inline-payload",
                    "Inline payload",
                    "Show payload previews in the topic tree.",
                    div().h_8().h_flex().items_center().child(
                        Switch::new("inline-payload")
                            .accessibility_label("Inline payload")
                            .checked(Appearance::inline_payload(cx))
                            .on_change(move |enabled, _, cx| {
                                _ = view.update(cx, |view, cx| view.set_inline_payload(*enabled, cx));
                            }),
                    ),
                    options.layout().is_vertical(),
                    cx,
                )
            })
            .keywords(["inline", "json", "text", "payload", "preview", "topic", "tree", "appearance"]),
        );
        if Appearance::inline_payload(cx) {
            let view = cx.weak_entity();
            let max_chars = self.inline_payload_max_chars.clone();
            group = group.item(
                SettingItem::render(move |options, _, cx| {
                    let view = view.clone();
                    let limit_enabled = Appearance::inline_payload_limit_enabled(cx);
                    Self::appearance_setting(
                        "inline-payload-limit",
                        "Limit display length",
                        "Maximum payload size for inlining",
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Switch::new("inline-payload-limit")
                                    .accessibility_label("Limit display length")
                                    .checked(limit_enabled)
                                    .on_change(move |enabled, _, cx| {
                                        _ = view.update(cx, |view, cx| view.set_inline_payload_limit_enabled(*enabled, cx));
                                    }),
                            )
                            .child(
                                div()
                                    .id("inline-payload-max-chars")
                                    .test_support()
                                    .aria_label("Maximum payload characters")
                                    .flex_1()
                                    .min_w_0()
                                    .child(NumberInput::new(&max_chars).w_full().disabled(!limit_enabled)),
                            ),
                        options.layout().is_vertical(),
                        cx,
                    )
                })
                .keywords(["inline", "payload", "length", "limit", "characters", "display"]),
            );
        }
        group = group.item(reduce_motion);
        if let Some(error) = self.error.clone() {
            group = group.footer(move |_, cx| {
                div()
                    .id("appearance-error")
                    .test_support()
                    .role(Role::Alert)
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
            });
        }
        let mut page = SettingPage::new("Appearance").resettable(false).group(group).group(mode_group);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let view = cx.weak_entity();
            page = page.group(SettingGroup::new().item(
                SettingItem::render(move |_, _, cx| Self::theme_section(view.clone(), mode, cx)).keywords(["theme", "appearance", "color"]),
            ));
        }
        page
    }

    fn about_page(&self) -> SettingPage {
        SettingPage::new("About").resettable(false).group(
            SettingGroup::new().item(
                SettingItem::render(|_, _, cx| {
                    let link_color = cx.theme().link;
                    let focus_background = cx.theme().muted;
                    div()
                        .id("about-application")
                        .test_support()
                        .h_flex()
                        .items_center()
                        .gap_4()
                        .child(
                            div()
                                .id("about-logo")
                                .test_support()
                                .aria_label("TopQ logo")
                                .size(rems(ABOUT_LOGO_SIZE_REM))
                                .flex_none()
                                .child(
                                    img(|window: &mut Window, cx: &mut App| {
                                        let side = AboutLogo::pixel_size(window.rem_size(), window.scale_factor());
                                        window.use_asset::<AboutLogo>(&side, cx)
                                    })
                                    .size_full()
                                    .object_fit(ObjectFit::Contain),
                                ),
                        )
                        .child(
                            div()
                                .v_flex()
                                .min_w_0()
                                .gap_1()
                                .child(Label::new("TopQ").text_lg().font_semibold())
                                .child(
                                    div()
                                        .id("about-version")
                                        .test_support()
                                        .aria_label(concat!("Version ", env!("CARGO_PKG_VERSION")))
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(concat!("Version ", env!("CARGO_PKG_VERSION"))),
                                )
                                .child(
                                    div()
                                        .id("about-github")
                                        .test_support()
                                        .aria_label("Source code")
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id("about-github-icon")
                                                .test_support()
                                                .size_4()
                                                .flex_none()
                                                .child(Icon::new(AssetIconName::Github).size_4()),
                                        )
                                        .child(
                                            Link::new("about-github-link")
                                                .accessibility_label("Source code")
                                                .href("https://github.com/dirkvdb/topq")
                                                .open_with(|url, _, _, cx| cx.open_url(url))
                                                .text_sm()
                                                .text_color(link_color)
                                                .text_decoration_1()
                                                .cursor_pointer()
                                                .hover(move |this| this.text_color(link_color.opacity(0.8)))
                                                .active(move |this| this.text_color(link_color.opacity(0.6)))
                                                .focus_visible(move |this| this.bg(focus_background).text_decoration_2())
                                                .child(div().id("about-github-label").test_support().child("Source code")),
                                        ),
                                ),
                        )
                })
                .keywords(["about", "TopQ", "version", "GitHub", "source", "code"]),
            ),
        )
    }

    fn appearance_setting(
        id: &'static str,
        title: &'static str,
        description: &'static str,
        control: impl IntoElement,
        stacked: bool,
        cx: &App,
    ) -> AnyElement {
        let text = div()
            .v_flex()
            .min_w_0()
            .gap_1()
            .when(!stacked, |this| this.flex_1())
            .child(
                div()
                    .id(SharedString::from(format!("{id}-label")))
                    .test_support()
                    .h_flex()
                    .when(!stacked, |this| this.min_h_8())
                    .child(Label::new(title).text_sm().font_semibold()),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{id}-description")))
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(description),
            );
        div()
            .w_full()
            .map(|this| {
                if stacked {
                    this.v_flex().gap_2()
                } else {
                    this.h_flex().items_start().gap_6()
                }
            })
            .child(text)
            .child(div().w_56().max_w_full().flex_none().child(control))
            .into_any_element()
    }

    fn appearance_heading(title: &'static str, description: &'static str, cx: &App) -> Div {
        div()
            .v_flex()
            .gap_1()
            .child(div().font_semibold().child(title))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(description))
    }

    fn appearance_card_group(id: &'static str, label: &'static str, orientation: Orientation) -> Stateful<Div> {
        // Kit's RadioGroup selects on arrow navigation. Keep each card a Tab stop so
        // moving focus doesn't change or save the appearance until activation.
        div().id(id).role(Role::RadioGroup).aria_label(label).aria_orientation(orientation)
    }

    fn appearance_mode_choices(view: WeakEntity<Self>, cx: &App) -> impl IntoElement {
        let light = Self::theme_preview_colors(&cx.theme().light_theme);
        let dark = Self::theme_preview_colors(&cx.theme().dark_theme);
        div().id("appearance-mode").test_support().child(
            Self::appearance_card_group("appearance-mode-choices", "Appearance mode", Orientation::Horizontal)
                .h_flex()
                .flex_wrap()
                .gap_4()
                .children(
                    [
                        ("mode-light", AppearanceMode::Light.label(), AppearanceMode::Light),
                        ("mode-dark", AppearanceMode::Dark.label(), AppearanceMode::Dark),
                        ("mode-system", "Follow system", AppearanceMode::System),
                    ]
                    .map(|(id, label, mode)| Self::appearance_mode_card(view.clone(), id, label, mode, &light, &dark, cx)),
                ),
        )
    }

    fn appearance_mode_card(
        view: WeakEntity<Self>,
        id: &'static str,
        label: &'static str,
        mode: AppearanceMode,
        light: &ThemeColor,
        dark: &ThemeColor,
        cx: &App,
    ) -> Radio {
        let selected = Appearance::mode(cx) == mode;
        let accent = cx.theme().primary;
        let keyboard_view = view.clone();
        let preview = div()
            .id("mode-preview")
            .test_support()
            .h_flex()
            .w_full()
            .h_20()
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .border_2()
            .border_color(if selected { accent } else { cx.theme().border })
            .map(|preview| match mode {
                AppearanceMode::Light => preview.child(Self::mini_theme_window(light)),
                AppearanceMode::Dark => preview.child(Self::mini_theme_window(dark)),
                AppearanceMode::System => preview
                    .child(
                        div()
                            .h_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(Self::mini_theme_window(light).w(relative(2.))),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .justify_end()
                            .overflow_hidden()
                            .child(Self::mini_theme_window(dark).w(relative(2.))),
                    ),
            });
        Radio::new(id)
            .accessibility_label(label)
            .checked(selected)
            .v_flex()
            .items_center()
            .w(rems(9.))
            .max_w_full()
            .gap_2()
            .p_1()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(cx.theme().border.opacity(0.))
            .cursor_default()
            .hover(|style| style.bg(cx.theme().muted))
            .active(|style| style.bg(cx.theme().accent))
            .focus_visible(move |style| style.border_color(accent))
            .child(preview)
            .child(
                div()
                    .id("mode-label")
                    .test_support()
                    .h_flex()
                    .gap_2()
                    .text_sm()
                    .child(Self::appearance_radio_indicator(selected, cx))
                    .child(label),
            )
            .on_change(move |_, _, window, cx| {
                _ = view.update(cx, |view, cx| view.select_appearance_mode(mode, window, cx));
            })
            .on_action(move |_: &Confirm, window, cx| {
                cx.stop_propagation();
                _ = keyboard_view.update(cx, |view, cx| view.select_appearance_mode(mode, window, cx));
            })
    }

    fn mini_theme_window(colors: &ThemeColor) -> Div {
        let dot = |color| div().size_1().rounded_full().bg(color);
        div().w_full().h_full().flex_none().p_2().bg(colors.muted).child(
            div()
                .v_flex()
                .size_full()
                .rounded_sm()
                .overflow_hidden()
                .bg(colors.background)
                .child(
                    div()
                        .h_flex()
                        .h_3()
                        .flex_none()
                        .px_1()
                        .gap_0p5()
                        .bg(colors.title_bar)
                        .child(dot(colors.danger))
                        .child(dot(colors.warning))
                        .child(dot(colors.success)),
                )
                .child(
                    div()
                        .v_flex()
                        .p_1p5()
                        .gap_1()
                        .child(div().w_10().h_1().rounded_full().bg(colors.primary))
                        .child(div().w_16().max_w_full().h_1().rounded_full().bg(colors.foreground.opacity(0.35)))
                        .child(div().w_12().max_w_full().h_1().rounded_full().bg(colors.foreground.opacity(0.2))),
                ),
        )
    }

    fn appearance_radio_indicator(selected: bool, cx: &App) -> Div {
        div()
            .size_3()
            .flex_none()
            .h_flex()
            .justify_center()
            .rounded_full()
            .border_2()
            .border_color(if selected {
                cx.theme().primary
            } else {
                cx.theme().muted_foreground
            })
            .when(selected, |indicator| {
                indicator.child(div().size_1().rounded_full().bg(cx.theme().primary))
            })
    }

    fn reduce_motion_menu(view: WeakEntity<Self>, cx: &App) -> impl IntoElement + use<> {
        let label = Appearance::reduce_motion(cx).label();
        Button::new("reduce-motion")
            .w_full()
            .outline()
            .label(label)
            .accessibility_label(format!("Reduce motion: {label}"))
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, cx| {
                for reduce_motion in [ReduceMotion::System, ReduceMotion::On, ReduceMotion::Off] {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(reduce_motion.label())
                            .checked(Appearance::reduce_motion(cx) == reduce_motion)
                            .on_click(move |_, window, cx| {
                                _ = view.update(cx, |view, cx| view.set_reduce_motion(reduce_motion, window, cx));
                            }),
                    );
                }
                menu
            })
    }

    fn theme_section(view: WeakEntity<Self>, mode: ThemeMode, cx: &App) -> Div {
        let (id, title) = if mode.is_dark() {
            ("dark-themes", "Dark themes")
        } else {
            ("light-themes", "Light themes")
        };
        div().v_flex().gap_3().child(div().font_semibold().child(title)).child(
            Self::appearance_card_group(id, title, Orientation::Vertical)
                .flex()
                .flex_wrap()
                .gap_3()
                .children(
                    ThemeRegistry::global(cx)
                        .sorted_themes()
                        .into_iter()
                        .filter(|theme| theme.mode == mode)
                        .map(|theme| Self::theme_card(view.clone(), theme, cx)),
                ),
        )
    }

    fn theme_preview_colors(config: &Rc<ThemeConfig>) -> ThemeColor {
        let base = if config.mode.is_dark() {
            ThemeColor::dark()
        } else {
            ThemeColor::light()
        };
        let mut preview = Theme::from(base.as_ref());
        preview.apply_config(config);
        preview.colors
    }

    fn theme_card(view: WeakEntity<Self>, config: &Rc<ThemeConfig>, cx: &App) -> Radio {
        let colors = Self::theme_preview_colors(config);
        let name = config.name.clone();
        let keyboard_name = name.clone();
        let keyboard_view = view.clone();
        let mode = config.mode;
        let mode_label = if mode.is_dark() { "Dark" } else { "Light" };
        let selected = &name == cx.theme().theme_name();
        let accent = cx.theme().primary;
        let hover_border = cx.theme().muted_foreground;
        Radio::new((ElementId::from("theme"), name.clone()))
            .accessibility_label(format!("{name}, {mode_label} theme"))
            .checked(selected)
            .v_flex()
            .min_w_0()
            .w(rems(10.))
            .max_w_full()
            .h(rems(9.))
            .p_2()
            .gap_2()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().group_box)
            .styles(move |styles| styles.checked(|style| style.border_color(accent)))
            .cursor_default()
            .hover(move |style| style.border_color(if selected { accent } else { hover_border }))
            .active(|style| style.bg(cx.theme().accent))
            .focus_visible(|style| style.border_color(accent).bg(cx.theme().muted))
            .child(
                div()
                    .id("theme-swatch")
                    .test_support()
                    .v_flex()
                    .h_16()
                    .flex_none()
                    .w_full()
                    .p_2()
                    .gap_1()
                    .rounded(cx.theme().radius)
                    .overflow_hidden()
                    .bg(colors.background)
                    .child(div().w_10().h_1().rounded_full().bg(colors.primary))
                    .child(div().w_20().max_w_full().h_1().rounded_full().bg(colors.foreground.opacity(0.7)))
                    .child(div().w_12().max_w_full().h_1().rounded_full().bg(colors.foreground.opacity(0.4))),
            )
            .child(
                div()
                    .id("theme-label")
                    .test_support()
                    .h_flex()
                    .items_start()
                    .min_w_0()
                    .gap_1()
                    .text_sm()
                    .child(div().flex_1().min_w_0().h_10().line_clamp(2).child(name.clone()))
                    .child(
                        div()
                            .v_flex()
                            .items_end()
                            .gap_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(mode_label)
                            .when(selected, |label| {
                                label.child(Icon::new(IconName::Check).size_3().text_color(accent))
                            }),
                    ),
            )
            .on_change(move |_, _, window, cx| {
                _ = view.update(cx, |view, cx| view.select_theme(mode, name.clone(), window, cx));
            })
            .on_action(move |_: &Confirm, window, cx| {
                cx.stop_propagation();
                _ = keyboard_view.update(cx, |view, cx| view.select_theme(mode, keyboard_name.clone(), window, cx));
            })
    }

    fn select_appearance_mode(&mut self, mode: AppearanceMode, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = appearance::select_mode(mode, window, cx) {
            self.error = Some(error.localized_message());
        }
        cx.notify();
    }

    fn set_reduce_motion(&mut self, reduce_motion: ReduceMotion, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = appearance::set_reduce_motion(reduce_motion, cx) {
            self.error = Some(error.localized_message());
        }
        self.refresh_animation(window, cx);
        cx.notify();
    }

    fn set_inline_payload(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if let Err(error) = appearance::set_inline_payload(enabled, cx) {
            self.error = Some(error.localized_message());
        }
        cx.notify();
    }

    fn set_inline_payload_limit_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if let Err(error) = appearance::set_inline_payload_limit_enabled(enabled, cx) {
            self.error = Some(error.localized_message());
        }
        cx.notify();
    }

    pub(super) fn set_inline_payload_max_chars(&mut self, max_chars: usize, cx: &mut Context<Self>) {
        if max_chars == Appearance::inline_payload_max_chars(cx) {
            return;
        }
        if let Err(error) = appearance::set_inline_payload_max_chars(max_chars, cx) {
            self.error = Some(error.localized_message());
        }
        cx.notify();
    }

    fn select_theme(&mut self, mode: ThemeMode, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if Appearance::selected_theme(mode, cx) != name.as_str()
            && let Err(error) = appearance::select_theme(mode, name, window, cx)
        {
            self.error = Some(error.localized_message());
        }
        // Keep System following intact when configuring its inactive palette.
        if Appearance::mode(cx) != AppearanceMode::System && cx.theme().mode != mode {
            self.select_appearance_mode(
                if mode.is_dark() {
                    AppearanceMode::Dark
                } else {
                    AppearanceMode::Light
                },
                window,
                cx,
            );
        }
        cx.notify();
    }

    fn settings_section_label(section: &'static str, label: &'static str, icon: AssetIconName) -> impl IntoElement {
        div()
            .h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id(SharedString::from(format!("settings-section-{section}-icon")))
                    .test_support()
                    .size_4()
                    .flex_none()
                    .child(Icon::new(icon).size_4()),
            )
            .child(
                div()
                    .id(SharedString::from(format!("settings-section-{section}-label")))
                    .test_support()
                    .min_w_0()
                    .text_ellipsis()
                    .child(label),
            )
    }

    pub(super) fn settings_dialog(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut search_header = div().hidden();
        let search_header_style = search_header.style().clone();
        let mut hidden_sidebar = div().hidden();
        let sidebar_style = hidden_sidebar.style().clone();
        let connections_view = cx.weak_entity();
        let appearance_view = cx.weak_entity();
        let about_view = cx.weak_entity();
        let settings_page_ix = self.settings_page_ix;

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(cx.theme().background.opacity(0.8))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, _| {})
            .child(
                div()
                    .v_flex()
                    .w(relative(0.94))
                    .h(relative(0.88))
                    .max_w(rems(64.))
                    .min_h_0()
                    .overflow_hidden()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .flex_none()
                            .p_3()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(div().flex_1().text_lg().font_semibold().child("Settings"))
                            .child(
                                Button::new("close-settings")
                                    .small()
                                    .ghost()
                                    .icon(IconName::Close)
                                    .accessibility_label("Close settings")
                                    .tooltip("Close settings")
                                    .on_click(cx.listener(|view, _, window, cx| view.cancel_connection(window, cx))),
                            ),
                    )
                    .child(self.error_alerts(false, cx))
                    .child(
                        div()
                            .h_flex()
                            .items_stretch()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .id("settings-sections")
                                    .test_support()
                                    .v_flex()
                                    .w_48()
                                    .flex_none()
                                    .gap_1()
                                    .border_r_1()
                                    .border_color(cx.theme().border)
                                    .p_2()
                                    .child(
                                        Button::new("settings-section-connections")
                                            .small()
                                            .w_full()
                                            .justify_start()
                                            .ghost()
                                            .when(settings_page_ix == 0, |button| button.secondary())
                                            .accessibility_label("Connections")
                                            .child(Self::settings_section_label("connections", "Connections", AssetIconName::Network))
                                            .on_click(move |_, _, cx| {
                                                _ = connections_view.update(cx, |view, cx| view.select_settings_page(0, cx));
                                            }),
                                    )
                                    .child(
                                        Button::new("settings-section-appearance")
                                            .small()
                                            .w_full()
                                            .justify_start()
                                            .ghost()
                                            .when(settings_page_ix == 1, |button| button.secondary())
                                            .accessibility_label("Appearance")
                                            .child(Self::settings_section_label("appearance", "Appearance", AssetIconName::Palette))
                                            .on_click(move |_, _, cx| {
                                                _ = appearance_view.update(cx, |view, cx| view.select_settings_page(1, cx));
                                            }),
                                    )
                                    .child(
                                        Button::new("settings-section-about")
                                            .small()
                                            .w_full()
                                            .justify_start()
                                            .ghost()
                                            .when(settings_page_ix == 2, |button| button.secondary())
                                            .accessibility_label("About")
                                            .child(Self::settings_section_label("about", "About", AssetIconName::Info))
                                            .on_click(move |_, _, cx| {
                                                _ = about_view.update(cx, |view, cx| view.select_settings_page(2, cx));
                                            }),
                                    ),
                            )
                            .child(
                                div().flex_1().min_w_0().min_h_0().child(
                                    Settings::new(SharedString::from(format!("settings-pages:{}", self.settings_generation)))
                                        .pages([self.connections_page(cx), self.appearance_page(cx), self.about_page()])
                                        .default_selected_index(SelectIndex {
                                            page_ix: settings_page_ix,
                                            group_ix: None,
                                        })
                                        .sidebar_width(px(0.))
                                        .sidebar_size_range(px(0.)..px(0.))
                                        .sidebar_style(&sidebar_style)
                                        .header_style(&search_header_style),
                                ),
                            ),
                    ),
            )
            .focus_trap("settings-dialog", &self.settings_focus)
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::AboutLogo;
    use gpui_kit::{TestAppContext, px};
    use std::sync::Arc;

    #[test]
    fn about_logo_raster_size_tracks_display_scale_and_ui_zoom() {
        for (rem, scale, expected) in [
            (16., 1., 96),
            (16., 1.25, 120),
            (16., 1.5, 144),
            (16., 2., 192),
            (16., 3., 288),
            (20., 1., 120),
            (20., 2., 240),
            (17., 1.25, 128),
        ] {
            assert_eq!(AboutLogo::pixel_size(px(rem), scale), expected);
        }
    }

    #[gpui_kit::test]
    fn about_logo_prescales_with_antialiased_alpha_and_reuses_cached_images(cx: &mut TestAppContext) {
        for side in [96, 120, 144, 192, 240, 288] {
            assert!(cx.update(|cx| cx.fetch_asset::<AboutLogo>(&side)).is_none());
            cx.run_until_parked();
            let image = cx.update(|cx| cx.fetch_asset::<AboutLogo>(&side)).unwrap().unwrap();
            assert_eq!(image.size(0).width.0, side as i32);
            assert_eq!(image.size(0).height.0, side as i32);
            let bytes = image.as_bytes(0).unwrap();
            assert_eq!(bytes.len(), (side * side * 4) as usize);
            assert!(bytes.chunks_exact(4).any(|pixel| pixel[3] == 0));
            assert!(bytes.chunks_exact(4).any(|pixel| pixel[3] > 0 && pixel[3] < 255));
            assert!(bytes.chunks_exact(4).any(|pixel| pixel[3] == 255));
            let cached = cx.update(|cx| cx.fetch_asset::<AboutLogo>(&side)).unwrap().unwrap();
            assert!(Arc::ptr_eq(&image, &cached));
        }
    }
}
