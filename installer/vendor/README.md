# Bundled third-party binaries

`MicrosoftEdgeWebView2Setup.exe` is Microsoft's official Evergreen Bootstrapper for the
WebView2 runtime (the component that renders the interface on Windows).

- Source: https://go.microsoft.com/fwlink/p/?LinkId=2124703
- SHA-256: `aa0d34bc63ae42c4f6164c2ee6ecfdf573004a2d073234ef23394a8d8ada2577`
- Size: 1,993,952 bytes

The installer only runs it when the WebView2 runtime is missing. It downloads the
runtime from Microsoft at install time, so an internet connection is required for
that step. Windows 11 ships with WebView2; most Windows 10 installations already
have it.
