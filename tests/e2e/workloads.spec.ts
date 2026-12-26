import AxeBuilder from "@axe-core/playwright";
import { expect } from "@playwright/test";
import { test } from "./browser";
import type { Page } from "@playwright/test";

const WINDOW_SIZES = [
  { width: 1280, height: 800 },
  { width: 1024, height: 700 },
  { width: 720, height: 480 },
] as const;

async function expectNoAccessibilityViolations(page: Page): Promise<void> {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
}

async function selectWorkloads(page: Page): Promise<void> {
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", {
      name: "Workloads",
    })
    .click();
}

for (const length of [75, 98, 128] as const) {
  for (const theme of ["light", "dark"] as const) {
    test(`forbidden guidance stays readable for ${length}-character context in ${theme}`, async ({
      page,
    }) => {
      const contextLabel = `context-${"a".repeat(length - 8)}`;
      await page.setViewportSize({ width: 720, height: 480 });
      await page.emulateMedia({ colorScheme: theme });
      await page.addInitScript((label) => {
        const invoke = async (command: string): Promise<unknown> => {
          switch (command) {
            case "get_appearance_settings":
              return { theme: "system", density: "comfortable" };
            case "get_credential_storage_status":
              return { mode: "session_only" };
            case "list_kubernetes_credentials":
              return [
                {
                  credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
                  context_label: label,
                  storage_mode: "session_only",
                },
              ];
            case "open_kubernetes_session":
              return {
                session_id: "kube-session-15",
                context_label: label,
                storage_mode: "session_only",
              };
            case "list_kubernetes_pods":
              throw {
                code: "KUBERNETES_FORBIDDEN",
                action: command,
                target: null,
                retryable: false,
                message: "The Kubernetes API server denied the request for this credential.",
              };
            default:
              return null;
          }
        };
        Object.assign(globalThis, { isTauri: true, __TAURI_INTERNALS__: { invoke } });
      }, contextLabel);
      await page.goto("/");
      await selectWorkloads(page);
      await page.getByRole("button", { name: "Load saved contexts" }).click();
      await page.getByRole("button", { name: "Open Kubernetes session" }).click();
      await page.getByRole("textbox", { name: "Namespace" }).fill("payments");
      await page.getByRole("button", { name: "List Pods" }).click();
      const alert = page.getByRole("alert");
      await expect(alert).toContainText(contextLabel);
      await expect(alert).toContainText("denied");
      await expect(alert).toContainText("payments");
      await expect(alert).toContainText(/another namespace|another credential/iu);
      const geometry = await alert.evaluate((element) => {
        const card = element.getBoundingClientRect();
        const main = element.closest("main");
        if (main === null) throw new Error("Workloads main is missing");
        const lines: { left: number; right: number; top: number; bottom: number }[] = [];
        const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
        let node = walker.nextNode();
        while (node !== null) {
          if ((node.textContent ?? "").trim() !== "") {
            const range = document.createRange();
            range.selectNodeContents(node);
            for (const rect of range.getClientRects())
              if (rect.width > 0 && rect.height > 0)
                lines.push({
                  left: rect.left,
                  right: rect.right,
                  top: rect.top,
                  bottom: rect.bottom,
                });
          }
          node = walker.nextNode();
        }
        return {
          card: { left: card.left, right: card.right, top: card.top, bottom: card.bottom },
          lines,
          mainWidth: main.clientWidth,
          mainScrollWidth: main.scrollWidth,
          viewportWidth: innerWidth,
          viewportHeight: innerHeight,
        };
      });
      expect(geometry.lines.length).toBeGreaterThan(0);
      expect
        .soft(geometry.mainScrollWidth, "main horizontal overflow")
        .toBeLessThanOrEqual(geometry.mainWidth);
      for (const line of geometry.lines) {
        expect
          .soft(line.left, "alert line left")
          .toBeGreaterThanOrEqual(Math.max(0, geometry.card.left));
        expect
          .soft(line.right, "alert line right")
          .toBeLessThanOrEqual(Math.min(geometry.card.right, geometry.viewportWidth));
        expect
          .soft(line.top, "alert line top")
          .toBeGreaterThanOrEqual(Math.max(0, geometry.card.top));
        expect
          .soft(line.bottom, "alert line bottom")
          .toBeLessThanOrEqual(Math.min(geometry.card.bottom, geometry.viewportHeight));
      }
      await page.getByRole("textbox", { name: "Namespace" }).fill("draft-only");
      await expect(alert).toContainText("denied");
      await expect(alert).toContainText("payments");
      await expect(alert).not.toContainText("draft-only");
    });
  }
}

for (const label of ["synthetic-workloads", `context-${"a".repeat(67)}`]) {
  test(`keeps footer identities within the viewport for a ${label.length}-character context`, async ({
    page,
  }) => {
    await page.addInitScript((contextLabel) => {
      const invoke = async (
        command: string,
        args: Record<string, unknown> = {},
      ): Promise<unknown> => {
        switch (command) {
          case "get_appearance_settings":
            return { theme: "system", density: "comfortable" };
          case "get_credential_storage_status":
            return { mode: "persistent_with_session_only" };
          case "list_kubernetes_credentials":
            return [
              {
                credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
                context_label: contextLabel,
                storage_mode: "session_only",
              },
            ];
          case "open_kubernetes_session":
            return {
              session_id: "kube-session-15",
              context_label: contextLabel,
              storage_mode: "session_only",
            };
          case "list_kubernetes_pods":
            return {
              session_id: "kube-session-15",
              namespace: "default",
              resource_version: "rv-1",
              complete: true,
              items: [],
            };
          case "import_talosconfig":
            return {
              session_id: "talos-session-1",
              context_name: "synthetic-talos",
              endpoints: ["10.79.0.2"],
              nodes: ["10.79.0.4"],
              storage_mode: "session_only",
            };
          case "start_talos_probe": {
            const channel = args.channel;
            if (typeof channel !== "object" || channel === null) throw new Error("missing channel");
            Reflect.set(globalThis, "__emitTalos", () => {
              const callback: unknown = Reflect.get(channel, "onmessage");
              if (typeof callback !== "function") throw new Error("missing channel callback");
              callback({
                session_id: "talos-session-1",
                state: "healthy",
                version: "v1.14.1",
                stage: "running",
                ready: true,
                deleted: false,
                sequence: "0",
                generation: "1",
                snapshot: true,
              });
            });
            return await new Promise(() => undefined);
          }
          default:
            return null;
        }
      };
      Object.assign(globalThis, {
        isTauri: true,
        __TAURI_INTERNALS__: {
          invoke,
          transformCallback: () => 1,
          unregisterCallback: () => undefined,
        },
      });
    }, label);
    await page.goto("/");
    await selectWorkloads(page);
    await page.getByRole("button", { name: "Load saved contexts" }).click();
    await page.getByRole("button", { name: "Open Kubernetes session" }).click();
    await page.getByRole("button", { name: "List Pods" }).click();
    await expect(page.getByText("No Pods were found in this namespace.")).toBeVisible();
    await page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Talos" })
      .click();
    await page.getByRole("button", { name: "Import Talos config" }).click();
    await page.getByRole("button", { name: "Start read probe" }).click();
    await page.waitForFunction(() => typeof Reflect.get(globalThis, "__emitTalos") === "function");
    await page.evaluate(() => {
      const send: unknown = Reflect.get(globalThis, "__emitTalos");
      if (typeof send === "function") send();
    });
    await expect(page.getByText("Talos: healthy")).toBeVisible();
    const footer = page.getByRole("contentinfo", { name: "Status bar" });
    for (const size of WINDOW_SIZES) {
      await page.setViewportSize(size);
      for (const view of ["Home", "Workloads"]) {
        await page
          .getByRole("navigation", { name: "Primary" })
          .getByRole("button", { name: view })
          .click();
        await expect(footer).toContainText("namespace default");
        await expect(footer).toContainText("10.79.0.4");
        await expect(footer).toContainText("healthy");
        await expect(footer).toContainText(/vault/iu);
        await expect(footer).toContainText(/session-only/iu);
        const terms: readonly (readonly [string, string])[] = [
          ["Kubernetes", "namespace default"],
          ["Talos", "10.79.0.4"],
          ["Talos", "healthy"],
          ["Credentials", "vault"],
          ["Credentials", "session-only"],
          ...(label.length === 19 ? [["Kubernetes", label] as const] : []),
        ];
        for (const [name, term] of terms) {
          const value = await footer.locator("dd").evaluateAll(
            (items, expected) => {
              const item = items.find((element) =>
                element.parentElement?.querySelector("dt")?.textContent?.includes(expected.name),
              );
              if (item === undefined) return null;
              const walker = document.createTreeWalker(item, NodeFilter.SHOW_TEXT);
              let node = walker.nextNode();
              while (node !== null) {
                const start = node.textContent?.indexOf(expected.term) ?? -1;
                if (start >= 0) {
                  const range = document.createRange();
                  range.setStart(node, start);
                  range.setEnd(node, start + expected.term.length);
                  const text = range.getBoundingClientRect();
                  const container = item.getBoundingClientRect();
                  const footerBox = item.closest("footer")?.getBoundingClientRect();
                  return {
                    left: text.left,
                    right: text.right,
                    top: text.top,
                    bottom: text.bottom,
                    width: text.width,
                    containerLeft: container.left,
                    containerRight: container.right,
                    containerTop: container.top,
                    containerBottom: container.bottom,
                    footerLeft: footerBox?.left ?? 0,
                    footerRight: footerBox?.right ?? 0,
                    footerTop: footerBox?.top ?? 0,
                    footerBottom: footerBox?.bottom ?? 0,
                    viewport: innerWidth,
                    viewportHeight: innerHeight,
                  };
                }
                node = walker.nextNode();
              }
              return null;
            },
            { name, term },
          );
          expect.soft(value, `footer value is missing: ${name} ${term}`).not.toBeNull();
          if (value === null) continue;
          expect.soft(value.width, `${name} ${term} width`).toBeGreaterThan(0);
          expect
            .soft(value.left, `${name} ${term} left`)
            .toBeGreaterThanOrEqual(Math.max(value.footerLeft, value.containerLeft));
          expect
            .soft(value.right, `${name} ${term} right`)
            .toBeLessThanOrEqual(Math.min(value.footerRight, value.containerRight, value.viewport));
          expect
            .soft(value.top, `${name} ${term} top`)
            .toBeGreaterThanOrEqual(Math.max(0, value.footerTop, value.containerTop));
          expect
            .soft(value.bottom, `${name} ${term} bottom`)
            .toBeLessThanOrEqual(
              Math.min(value.footerBottom, value.containerBottom, value.viewportHeight),
            );
        }
      }
    }
  });
}

for (const transition of ["start", "stop"] as const) {
  test(`keyboard focus follows the ${transition} watch transition`, async ({ page }) => {
    await page.addInitScript(() => {
      let finish: ((value: string) => void) | undefined;
      const invoke = async (
        command: string,
        args: Record<string, unknown> = {},
      ): Promise<unknown> => {
        switch (command) {
          case "get_appearance_settings":
            return { theme: "system", density: "comfortable" };
          case "get_credential_storage_status":
            return { mode: "session_only" };
          case "list_kubernetes_credentials":
            return [
              {
                credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
                context_label: "synthetic-workloads",
                storage_mode: "session_only",
              },
            ];
          case "open_kubernetes_session":
            return {
              session_id: "kube-session-15",
              context_label: "synthetic-workloads",
              storage_mode: "session_only",
            };
          case "list_kubernetes_pods":
            return {
              session_id: "kube-session-15",
              namespace: "default",
              resource_version: "rv-1",
              complete: true,
              items: [],
            };
          case "open_kubernetes_pod_watch":
            return { session_id: "kube-session-15", subscription_id: "kube-watch-1" };
          case "acknowledge_kubernetes_pod_watch":
            return true;
          case "stream_kubernetes_pod_watch": {
            const channel = args.channel;
            if (typeof channel !== "object" || channel === null || !("onmessage" in channel))
              throw new Error("missing channel");
            Reflect.set(globalThis, "__emitWatch", (sequence: string, change: string) => {
              const callback: unknown = Reflect.get(channel, "onmessage");
              if (typeof callback !== "function") throw new Error("missing channel callback");
              callback({
                session_id: "kube-session-15",
                subscription_id: "kube-watch-1",
                generation: "1",
                sequence,
                change,
                items: [],
                pod: null,
                uid: null,
                name: null,
              });
            });
            return await new Promise((resolve) => {
              finish = resolve;
            });
          }
          case "stop_kubernetes_pod_watch":
            finish?.("stopped");
            return true;
          case "close_kubernetes_session":
            return true;
          default:
            return null;
        }
      };
      Object.assign(globalThis, {
        isTauri: true,
        __TAURI_INTERNALS__: {
          invoke,
          transformCallback: () => 1,
          unregisterCallback: () => undefined,
        },
      });
    });
    await page.goto("/");
    await selectWorkloads(page);
    await page.getByRole("button", { name: "Load saved contexts" }).click();
    await page.getByRole("button", { name: "Open Kubernetes session" }).click();
    await page.getByRole("button", { name: "List Pods" }).click();
    await expect(page.getByText("No Pods were found in this namespace.")).toBeVisible();
    const start = page.getByRole("button", { name: "Start live watch" });
    await start.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("button", { name: "Stop live watch" })).toBeVisible();
    await page.waitForFunction(() => typeof Reflect.get(globalThis, "__emitWatch") === "function");
    await page.evaluate(() => {
      const send: unknown = Reflect.get(globalThis, "__emitWatch");
      if (typeof send === "function") {
        send("1", "snapshot_begin");
        send("2", "snapshot_complete");
      }
    });
    await expect(page.getByText("Live Pod updates are current.")).toBeVisible();
    const stop = page.getByRole("button", { name: "Stop live watch" });
    if (transition === "start") {
      await expect(stop).toBeFocused();
    } else {
      await stop.focus();
      await page.keyboard.press("Enter");
      await expect(start).toBeFocused();
    }
  });
}

test("closing a session returns keyboard focus to a usable session control", async ({ page }) => {
  await page.addInitScript(() => {
    const invoke = async (command: string): Promise<unknown> => {
      switch (command) {
        case "get_appearance_settings":
          return { theme: "system", density: "comfortable" };
        case "get_credential_storage_status":
          return { mode: "session_only" };
        case "list_kubernetes_credentials":
          return [
            {
              credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
              context_label: "synthetic-workloads",
              storage_mode: "session_only",
            },
          ];
        case "open_kubernetes_session":
          return {
            session_id: "kube-session-15",
            context_label: "synthetic-workloads",
            storage_mode: "session_only",
          };
        case "close_kubernetes_session":
          return true;
        default:
          return null;
      }
    };
    Object.assign(globalThis, { isTauri: true, __TAURI_INTERNALS__: { invoke } });
  });
  await page.goto("/");
  await selectWorkloads(page);
  await page.getByRole("button", { name: "Load saved contexts" }).click();
  await page.getByRole("button", { name: "Open Kubernetes session" }).click();
  const close = page.getByRole("button", { name: "Close Kubernetes session" });
  await close.focus();
  await page.keyboard.press("Enter");
  await expect
    .poll(
      async () =>
        (await page
          .getByRole("combobox", { name: "Saved Kubernetes context" })
          .evaluate((element) => element === document.activeElement)) ||
        (await page
          .getByRole("button", { name: "Load saved contexts" })
          .evaluate((element) => element === document.activeElement)) ||
        (await page
          .getByRole("button", { name: "Open Kubernetes session" })
          .evaluate((element) => element === document.activeElement)),
    )
    .toBe(true);
});

test("the saved context picker supports keyboard selection and cancellation", async ({ page }) => {
  await page.addInitScript(() => {
    const invoke = async (
      command: string,
      args: Record<string, unknown> = {},
    ): Promise<unknown> => {
      switch (command) {
        case "get_appearance_settings":
          return { theme: "system", density: "comfortable" };
        case "get_credential_storage_status":
          return { mode: "session_only" };
        case "list_kubernetes_credentials":
          return [
            {
              credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
              context_label: "first-context",
              storage_mode: "session_only",
            },
            {
              credential_handle: "kubecred-BBBBBBBBBBBBBBBBBBBBBB",
              context_label: "second-context",
              storage_mode: "persistent",
            },
          ];
        case "open_kubernetes_session":
          Reflect.set(globalThis, "__openedContextHandle", args.credentialHandle);
          return {
            session_id: "kube-session-15",
            context_label: "second-context",
            storage_mode: "persistent",
          };
        default:
          return null;
      }
    };
    Object.assign(globalThis, { isTauri: true, __TAURI_INTERNALS__: { invoke } });
  });
  await page.goto("/");
  await selectWorkloads(page);
  await page.getByRole("button", { name: "Load saved contexts" }).click();
  const picker = page.getByRole("combobox", { name: "Saved Kubernetes context" });
  await page.keyboard.press("Tab");
  await expect(picker).toBeFocused();
  await picker.click();
  await expect(page.getByRole("listbox")).toBeVisible();
  await page.getByRole("option", { name: /second-context/u }).click();
  await expect(picker).toContainText("second-context");
  await picker.click();
  await page.getByRole("option", { name: /first-context/u }).click();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("listbox")).toBeVisible();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Escape");
  await expect(picker).toBeFocused();
  await expect(picker).toContainText("first-context");
  await page.keyboard.press("Enter");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(picker).toContainText("second-context");
  await page.getByRole("button", { name: "Open Kubernetes session" }).click();
  expect(await page.evaluate((): unknown => Reflect.get(globalThis, "__openedContextHandle"))).toBe(
    "kubecred-BBBBBBBBBBBBBBBBBBBBBB",
  );
});

test("the footer keeps primary context values readable at supported widths", async ({ page }) => {
  await page.addInitScript(() => {
    const invoke = async (command: string): Promise<unknown> => {
      switch (command) {
        case "get_appearance_settings":
          return { theme: "system", density: "comfortable" };
        case "get_credential_storage_status":
          return { mode: "persistent_with_session_only" };
        case "list_kubernetes_credentials":
          return [
            {
              credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
              context_label: "synthetic-workloads",
              storage_mode: "session_only",
            },
          ];
        case "open_kubernetes_session":
          return {
            session_id: "kube-session-15",
            context_label: "synthetic-workloads",
            storage_mode: "session_only",
          };
        case "list_kubernetes_pods":
          return {
            session_id: "kube-session-15",
            namespace: "default",
            resource_version: "rv-1",
            complete: true,
            items: [],
          };
        default:
          return null;
      }
    };
    Object.assign(globalThis, { isTauri: true, __TAURI_INTERNALS__: { invoke } });
  });
  await page.goto("/");
  await selectWorkloads(page);
  await page.getByRole("button", { name: "Load saved contexts" }).click();
  await page.getByRole("button", { name: "Open Kubernetes session" }).click();
  await page.getByRole("button", { name: "List Pods" }).click();
  await expect(page.getByText("No Pods were found in this namespace.")).toBeVisible();
  const footer = page.getByRole("contentinfo", { name: "Status bar" });
  for (const size of WINDOW_SIZES) {
    await page.setViewportSize(size);
    const values = await footer.locator("dd").evaluateAll((items) =>
      items.map((item) => ({
        text: item.textContent ?? "",
        width: item.clientWidth,
        contentWidth: item.scrollWidth,
      })),
    );
    const cluster = values.find((item) => item.text.includes("none connected"));
    const context = values.find((item) => item.text.includes("synthetic-workloads"));
    expect(cluster).toBeDefined();
    expect(context).toBeDefined();
    expect(cluster?.width).toBeGreaterThanOrEqual(cluster?.contentWidth ?? 0);
    expect(context?.width).toBeGreaterThanOrEqual(context?.contentWidth ?? 0);
    expect(context?.text).toContain("namespace default");
  }
  await expect(footer).not.toContainText("kube-session-15");
});

for (const size of [
  { width: 1280, height: 800, minimum: 14, contextLabel: "synthetic-workloads", theme: null },
  { width: 1024, height: 700, minimum: 0, contextLabel: "synthetic-workloads", theme: null },
  { width: 720, height: 480, minimum: 6, contextLabel: "synthetic-workloads", theme: null },
  {
    width: 720,
    height: 480,
    minimum: 6,
    contextLabel: `context-${"a".repeat(67)}`,
    theme: "light",
  },
  { width: 720, height: 480, minimum: 6, contextLabel: `context-${"a".repeat(67)}`, theme: "dark" },
  {
    width: 720,
    height: 480,
    minimum: 6,
    contextLabel: `context-${"a".repeat(90)}`,
    theme: "light",
  },
  { width: 720, height: 480, minimum: 6, contextLabel: `context-${"a".repeat(90)}`, theme: "dark" },
  {
    width: 720,
    height: 480,
    minimum: 6,
    contextLabel: `context-${"a".repeat(120)}`,
    theme: "light",
  },
  {
    width: 720,
    height: 480,
    minimum: 6,
    contextLabel: `context-${"a".repeat(120)}`,
    theme: "dark",
  },
] as const) {
  test(`measures whole Pod rows at ${size.width}x${size.height} with ${size.contextLabel.length}-character context ${size.theme ?? "system"}`, async ({
    page,
  }, testInfo) => {
    await page.setViewportSize(size);
    if (size.theme !== null) await page.emulateMedia({ colorScheme: size.theme });
    await page.addInitScript((contextLabel) => {
      const invoke = async (
        command: string,
        args: Record<string, unknown> = {},
      ): Promise<unknown> => {
        switch (command) {
          case "get_appearance_settings":
            return { theme: "system", density: "comfortable" };
          case "get_credential_storage_status":
            return { mode: "session_only" };
          case "list_kubernetes_credentials":
            return [
              {
                credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
                context_label: contextLabel,
                storage_mode: "session_only",
              },
            ];
          case "open_kubernetes_session":
            return {
              session_id: "kube-session-15",
              context_label: contextLabel,
              storage_mode: "session_only",
            };
          case "list_kubernetes_pods":
            return {
              session_id: "kube-session-15",
              namespace: args.namespace,
              resource_version: "rv-1",
              complete: true,
              items: Array.from({ length: 40 }, (_, index) => ({
                name: `pod-${index}`,
                namespace: args.namespace,
                uid: `uid-${index}`,
                resource_version: "rv-1",
                phase: "Running",
                readiness: "ready",
              })),
            };
          default:
            return null;
        }
      };
      Object.assign(globalThis, { isTauri: true, __TAURI_INTERNALS__: { invoke } });
    }, size.contextLabel);
    await page.goto("/");
    await selectWorkloads(page);
    await page.getByRole("button", { name: "Load saved contexts" }).click();
    await page.getByRole("button", { name: "Open Kubernetes session" }).click();
    await page.getByRole("button", { name: "List Pods" }).click();
    await expect(page.getByRole("row", { name: /pod-0 Running ready/u })).toBeAttached();
    const wholeRows = await page.locator("tbody tr").evaluateAll((rows) => {
      const footer = document
        .querySelector("footer[aria-label='Status bar']")
        ?.getBoundingClientRect();
      const header = document.querySelector("thead")?.getBoundingClientRect();
      return rows.filter((row) => {
        const bounds = row.getBoundingClientRect();
        let parent = row.parentElement;
        let top = header?.bottom ?? 0;
        let bottom = Math.min(footer?.top ?? innerHeight, innerHeight);
        while (parent !== null) {
          const style = getComputedStyle(parent);
          if (/(auto|scroll|hidden|clip)/u.test(style.overflowY)) {
            const clip = parent.getBoundingClientRect();
            top = Math.max(top, clip.top);
            bottom = Math.min(bottom, clip.bottom);
          }
          parent = parent.parentElement;
        }
        return bounds.top >= top && bounds.bottom <= bottom && bounds.height > 0;
      }).length;
    });
    await testInfo.attach("whole-pod-rows", { body: String(wholeRows), contentType: "text/plain" });
    if (size.contextLabel.length >= 75) {
      const bounds = await page
        .getByRole("heading", { level: 1, name: /Workloads/u })
        .evaluate((heading) => {
          const main = heading.closest("main");
          if (main === null) throw new Error("Workloads main is missing");
          const headingBox = heading.getBoundingClientRect();
          const mainBox = main.getBoundingClientRect();
          return {
            headingLeft: headingBox.left,
            headingRight: headingBox.right,
            headingScrollWidth: heading.scrollWidth,
            headingWidth: heading.clientWidth,
            mainLeft: mainBox.left,
            mainRight: mainBox.right,
            mainScrollWidth: main.scrollWidth,
            mainWidth: main.clientWidth,
            viewport: innerWidth,
          };
        });
      expect.soft(wholeRows, "whole visible Pod rows").toBeGreaterThanOrEqual(size.minimum);
      expect
        .soft(bounds.mainScrollWidth, "main horizontal overflow")
        .toBeLessThanOrEqual(bounds.mainWidth);
      expect
        .soft(bounds.headingScrollWidth, "heading horizontal overflow")
        .toBeLessThanOrEqual(bounds.headingWidth);
      expect.soft(bounds.headingLeft).toBeGreaterThanOrEqual(bounds.mainLeft);
      expect
        .soft(bounds.headingRight)
        .toBeLessThanOrEqual(Math.min(bounds.mainRight, bounds.viewport));
    } else {
      expect(wholeRows).toBeGreaterThanOrEqual(size.minimum);
    }
    const fixedElements = [
      page.getByRole("menubar", { name: "Application menu" }),
      page.getByRole("navigation", { name: "Primary" }),
      page.getByRole("heading", { level: 1, name: /Workloads/u }),
      page.locator("thead"),
      page.getByRole("contentinfo", { name: "Status bar" }),
    ];
    const before = await Promise.all(
      fixedElements.map(async (element) => await element.boundingBox()),
    );
    await page.getByRole("row", { name: /pod-39 Running ready/u }).scrollIntoViewIfNeeded();
    const after = await Promise.all(
      fixedElements.map(async (element) => await element.boundingBox()),
    );
    for (const [index, box] of before.entries()) {
      expect(box).not.toBeNull();
      expect(after[index]?.y).toBeCloseTo(box?.y ?? -1, 0);
    }
    const sizes = await page.evaluate(() => ({
      table: Number.parseFloat(
        getComputedStyle(document.querySelector("tbody tr") ?? document.body).fontSize,
      ),
      label: Number.parseFloat(
        getComputedStyle(document.querySelector("label span") ?? document.body).fontSize,
      ),
      windowScroll: window.scrollY,
    }));
    expect(sizes.table).toBeGreaterThanOrEqual(13);
    expect(sizes.table).toBeLessThanOrEqual(14);
    expect(sizes.label).toBeGreaterThanOrEqual(12);
    expect(sizes.windowScroll).toBe(0);
  });
}

test("the native transport lists scoped Pod summaries and keeps context visible", async ({
  page,
}) => {
  await page.addInitScript(() => {
    const invoke = async (
      command: string,
      args: Record<string, unknown> = {},
    ): Promise<unknown> => {
      switch (command) {
        case "get_appearance_settings":
          return { theme: "system", density: "comfortable" };
        case "get_credential_storage_status":
          return { mode: "session_only" };
        case "list_kubernetes_credentials":
          return [
            {
              credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
              context_label: "synthetic-workloads",
              storage_mode: "session_only",
            },
          ];
        case "open_kubernetes_session":
          return {
            session_id: "kube-session-15",
            context_label: "synthetic-workloads",
            storage_mode: "session_only",
          };
        case "list_kubernetes_pods": {
          if (args.namespace === "forbidden") {
            throw {
              code: "KUBERNETES_FORBIDDEN",
              action: "list_kubernetes_pods",
              target: null,
              retryable: false,
              message: "The Kubernetes API server denied the request for this credential.",
            };
          }
          return {
            session_id: "kube-session-15",
            namespace: args.namespace,
            resource_version: "rv-105",
            complete: true,
            items: [
              {
                name: "api-0",
                namespace: args.namespace,
                uid: "uid-api-0",
                resource_version: "rv-105",
                phase: "Running",
                readiness: "ready",
              },
            ],
          };
        }
        case "close_kubernetes_session":
          return true;
        default:
          return null;
      }
    };
    Object.assign(globalThis, { isTauri: true, __TAURI_INTERNALS__: { invoke } });
  });

  await page.goto("/");
  await selectWorkloads(page);
  await page.getByRole("button", { name: "Load saved contexts" }).click();
  await page.getByRole("button", { name: "Open Kubernetes session" }).click();
  const statusBar = page.getByRole("contentinfo", { name: "Status bar" });
  await expect(statusBar).toContainText("synthetic-workloads");
  await expect(page.getByText(/kube-session-15/u)).toHaveCount(0);
  await page.getByRole("button", { name: "List Pods" }).click();
  await expect(page.getByRole("row", { name: /api-0 Running ready/u })).toBeVisible();

  await expect(statusBar).toContainText("Kubernetes: synthetic-workloads · namespace default");

  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
    for (const size of WINDOW_SIZES) {
      await page.setViewportSize(size);
      await expect(page.getByRole("row", { name: /api-0 Running ready/u })).toBeVisible();
      const layout = await page.evaluate(() => {
        const shell = document.querySelector("#root > div");
        const footer = document.querySelector("footer[aria-label='Status bar']");
        return {
          horizontalOverflow:
            document.documentElement.scrollWidth - document.documentElement.clientWidth,
          shellBottom: shell?.getBoundingClientRect().bottom,
          footerBottom: footer?.getBoundingClientRect().bottom,
          viewportHeight: innerHeight,
        };
      });
      expect(layout.horizontalOverflow).toBe(0);
      expect(layout.shellBottom).toBeLessThanOrEqual(layout.viewportHeight);
      expect(layout.footerBottom).toBeLessThanOrEqual(layout.viewportHeight);
      await expectNoAccessibilityViolations(page);
    }
  }

  await page.getByRole("textbox", { name: "Namespace" }).fill("forbidden");
  await page.getByRole("button", { name: "List Pods" }).click();
  await expect(page.getByRole("alert")).toHaveText(/denied|forbidden|lacks/iu);
  await expectNoAccessibilityViolations(page);
});
