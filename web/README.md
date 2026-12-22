# The page to try the check

`page/` is a website without a server: one HTML file, two scripts, and the shortcut audit of the tool, compiled to WebAssembly. `src/lib.rs` uses the same source files as the tool, so the page and the tool cannot give different answers. Nothing that a visitor types leaves the browser.

Build it, test it, look at it:

```sh
rustup target add wasm32-unknown-unknown
cd web
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/rustsure_web.wasm page/rustsure.wasm
node check.mjs
python -m http.server --directory page 8000   # http://localhost:8000
```

The workflow `page.yml` puts it on GitHub Pages. It only runs when a maintainer starts it.

The font is [Atkinson Hyperlegible Next](https://github.com/googlefonts/atkinson-hyperlegible-next) by the Braille Institute, under the [Open Font License](page/fonts/OFL.txt).
