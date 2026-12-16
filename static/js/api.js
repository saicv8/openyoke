// The one place the frontend reaches the Rust backend. Tauri injects
// `window.__TAURI__` (`withGlobalTauri` in tauri.conf.json); every other module
// imports from here, so nothing else depends on that global.
export const { invoke, Channel } = window.__TAURI__.core;

/// The app's version, from tauri.conf.json.
export const getVersion = () => window.__TAURI__.app.getVersion();
