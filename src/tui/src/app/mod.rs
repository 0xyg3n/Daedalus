pub mod agent_activity;
pub mod agent_identity;
pub mod agent_tools;
pub mod armonia_names;
pub mod armonia_status;
pub mod backend;
pub mod cli;
pub(crate) mod codex_fork;
#[cfg(target_os = "linux")]
mod codex_hook_binding;
pub mod codex_state;
pub mod config;
pub mod control_audit;
pub mod control_menu;
#[cfg(test)]
mod control_port_tests;
pub mod control_settings;
pub mod cutover;
pub mod dashboard;
pub mod dashboard_menu;
pub mod demo;
pub mod dependencies;
pub mod diagnostics;
pub mod dialog_text;
pub mod discovery_budget;
pub mod fork_licenses;
pub mod gateway;
pub mod gateway_config;
pub mod grok_state;
pub mod harness_control;
pub mod harness_menu;
pub mod herdr_hooks;
mod herdr_resize;
#[cfg(any(windows, test))]
pub mod hermes_sessions;
pub mod history;
pub mod history_menu;
pub mod hook_bridges;
pub mod hook_cli;
pub mod hook_dispatch;
pub mod hook_effects;
pub mod hook_install;
pub mod hook_launch;
pub mod hook_menu;
pub mod hook_reload;
pub mod hook_runtime;
pub mod hook_uninstall;
pub mod hooks;
mod import_budget;
pub mod interface_settings;
pub mod inventory;
pub mod memory;
pub mod memory_config;
pub mod memory_menu;
pub mod memory_status;
pub mod migration;
pub mod orchestration;
pub mod orchestration_menu;
pub mod pane_launch;
pub mod permissions;
pub mod presentation;
pub mod project;
pub mod project_menu;
pub mod public_cli;
pub mod registry;
pub mod remote;
pub mod route_cli;
pub mod runtime_settings;
pub mod session_actions;
pub mod session_cli;
pub mod session_menu;
pub mod setup;
pub mod startup;
pub mod telegram;
pub mod telegram_admin;
pub mod telegram_cli;
pub mod telegram_commands;
pub mod telegram_config;
pub mod telegram_feedback;
pub mod telegram_feeder;
pub mod telegram_launch;
pub mod telegram_menu;
pub mod telegram_rename;
pub mod telegram_runtime;
pub mod telegram_service;
pub mod telegram_stream;
pub mod telegram_supervisor;
pub mod terminal_cli;
pub mod terminal_resize;
pub(crate) mod timing;
pub mod tree;
pub(crate) mod tree_layout;
pub(crate) mod tree_relations;
pub mod wizard;
pub mod wizard_menu;
pub mod workflow_menu;
pub mod workspace_actions;

pub mod instances;

pub mod update;
pub(crate) mod view_history;
pub(crate) mod view_records;
#[cfg(windows)]
pub mod windows_install;

pub mod workspace_usage;

pub mod workspace_api;

pub mod native_terminal;

pub mod harness_detection;

pub mod herdr_integration;

#[cfg(unix)]
pub mod native_client;

mod herdr_attaches;
pub mod pane_access;
pub mod quick_launch;

pub mod launch_profiles;
