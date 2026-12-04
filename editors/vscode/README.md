# Maui for VS Code

Syntax highlighting for [Maui](https://github.com/robconery/maui-lang) source files (`.mz`), plus two color themes drawn from Maui's logo: Maui Dark and Maui Light.

The grammar follows `docs/REFERENCE.md` and the compiler's lexer. It colors each part of a module the way you read it:

- **Architecture:** `module`, `owns`, `uses`, `port` and the names they declare.
- **Contract:** `requires`, `ensures`, `because "reason"`, `before` and `result`.
- **Tests:** `example` and its name, `given`, `then`, `rejected`.
- **Body:** `does`, `let`, `when`, `otherwise`, calls such as `Ledger.save` and `withdraw 30, from: account`.

Characters the compiler rejects, such as tabs, brackets, semicolons, number separators (`2,000`) and unclosed text, show as errors while you type.

Editing defaults for `.mz` files: two-space indent with spaces, indentation-based folding, and Toggle Line Comment writes `note`.

## Install from a clone

```bash
ln -s "$PWD/editors/vscode" ~/.vscode/extensions/robconery.maui-0.1.0
```

Then run **Developer: Reload Window**. Pick a theme with **Preferences: Color Theme**.

To build a `.vsix` instead: `npx @vscode/vsce package` in this folder.
