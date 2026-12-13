//! Small rendering helpers shared by the views.

use chrono::NaiveDate;
use crm_core::ObjectApiName;
use crm_core::dates::describe_relative;
use crm_core::record::TaskItem;
use crm_core::view_model::{DueState, task_due_state};
use gpui_kit::assets::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Events views send to their workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavigatorEvent {
    /// Show the record in the preview tab without moving focus.
    Preview(crm_core::RecordRef),
    /// Open the record in a kept tab and focus it.
    Open(crm_core::RecordRef),
}

/// The icon for a standard object; other objects share a generic one.
pub fn object_icon(object: &ObjectApiName) -> IconName {
    match object.as_str() {
        "Account" => IconName::Building2,
        "Contact" => IconName::Users,
        "Opportunity" => IconName::Handshake,
        "Task" => IconName::ListTodo,
        _ => IconName::File,
    }
}

pub fn section_label(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .font_semibold()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

pub fn due_chip(task: &TaskItem, today: NaiveDate, cx: &App) -> AnyElement {
    let Some(due) = task.due else {
        return div().into_any_element();
    };
    let state = task_due_state(task, today);
    let color = match state {
        DueState::Overdue => cx.theme().danger,
        DueState::Today => cx.theme().warning,
        _ => cx.theme().muted_foreground,
    };
    let text = match state {
        DueState::Overdue => {
            let days = (today - due).num_days();
            if days == 1 {
                "Yesterday".to_owned()
            } else {
                format!("{days} days overdue")
            }
        }
        _ => describe_relative(due, today),
    };
    div()
        .flex_none()
        .text_xs()
        .text_color(color)
        .when(state == DueState::Overdue, |d| d.font_semibold())
        .child(text)
        .into_any_element()
}

pub fn empty_state(
    icon: IconName,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
    cx: &App,
) -> Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .p_8()
        .text_center()
        .child(
            Icon::new(icon)
                .large()
                .text_color(cx.theme().muted_foreground),
        )
        .child(div().text_sm().font_semibold().child(title.into()))
        .child(
            div()
                .max_w(px(360.))
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(body.into()),
        )
}

/// A muted inline hint with a leading icon.
pub fn hint(icon: IconName, text: impl Into<SharedString>, cx: &App) -> Div {
    h_flex()
        .gap_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(icon).xsmall())
        .child(text.into())
}
