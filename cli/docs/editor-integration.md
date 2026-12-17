# Editor setup for `reviewal lsp`

`reviewal lsp` is a standard language server over stdio. It shows notes as inlay hints, hovers,
diagnostics, code actions and code lens, so any editor with an LSP client can display them. Put
`reviewal` on your PATH first (`npm link` in `cli/`).

- **VS Code** needs a small client extension using `vscode-languageclient`, with `ServerOptions` set
  to `{command: "reviewal", args: ["lsp"]}`
  ([guide](https://code.visualstudio.com/api/language-extensions/language-server-extension-guide)).
  Not written yet.
- **JetBrains:**
  - [LSP4IJ](https://github.com/redhat-developer/lsp4ij) (all IDE flavours, 2025.3+) has a
    *User-defined language server* dialog where you enter `reviewal lsp`. No plugin is needed
    ([docs](https://github.com/redhat-developer/lsp4ij/blob/main/docs/UserDefinedLanguageServer.md)).
  - The native LSP API (commercial IDEs, 2023.2+) requires a plugin
    ([docs](https://plugins.jetbrains.com/docs/intellij/language-server-protocol.html)).
- **Neovim:** `vim.lsp.start({ name = 'reviewal', cmd = { 'reviewal', 'lsp' }, root_dir = vim.fs.root(0, '.git') })`.

Some editors keep inlay hints and code lens off by default; turn them on to see notes at the end of
a line. Positions the server sends always fit an LSP `uinteger`, and `test/lsp.test.ts` asserts it.
