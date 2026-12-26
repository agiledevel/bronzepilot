---
name: e2e-testing
description: Use when writing or running Playwright flows or native WebDriver specs, or when capturing evidence for a rendered change.
---

# Browser and native tests

| Boundary | Location | Proves |
| --- | --- | --- |
| Browser with a named mock transport | `tests/e2e/`, `pnpm test:e2e` | Rendering, keyboard, accessibility, view states |
| Real Tauri application | `tests/native/`, `pnpm test:native` | IPC, capabilities, channels, helper, packaged CSP and assets |
| Real X11 input | `tests/native-x11/` | Keyboard input that the WebDriver plugin only simulates |

Never present browser results as native or cluster evidence.

## Write a test

- Use role and text locators. Wait on an observable condition with `expect`, never on time or network silence.
- Every test owns its page and mock state. Tests in one file run in parallel.
- Cover the failure and denied states, not only success. Run axe in both color modes.
- Native specs restore baseline counts of workers, listeners and processes. Callbacks passed to `execute` run in the WebView and cannot use module helpers.
- Check once that a regression test fails without its fix.

## Failures

Playwright keeps a trace in `test-results/`; open it with `pnpm exec playwright show-trace`. The harness attaches page lifecycle and focus evidence. The menu focus flake B11 is [recorded and unexplained](../../../docs/verification/s0-native-keyboard-acceptance.md); report a recurrence with its trace instead of rerunning it away.

## Rendered evidence

For a rendered change inspect the affected states in light and dark mode at 1280×800, 1024×700 and 720×480. Check that the window does not scroll, the target stays visible, focus returns, and long names, empty, partial, stale and error states read correctly. Save screenshots in the issue's scratch directory and attach only those without private data.
