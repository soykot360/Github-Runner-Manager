// Loads the interface, which is written in Rust (crates/ui), with its fonts and stylesheet.
import '@ibm/plex-sans/css/ibm-plex-sans-default.min.css';
import '@ibm/plex-mono/css/ibm-plex-mono-default.min.css';
import './app.scss';
import start from '../pkg/ghrunner-ui.js';
import wasm from '../pkg/ghrunner-ui_bg.wasm?url';

await start({ module_or_path: wasm });
