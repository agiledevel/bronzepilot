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
  { width: 1280, height: 800, minimum: 14 },
  { width: 1024, height: 700, minimum: 0 },
  { width: 720, height: 480, minimum: 6 },
] as const) {
  test(`measures whole Pod rows at ${size.width}x${size.height}`, async ({ page }, testInfo) => {
    await page.setViewportSize(size);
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
    });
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
    expect(wholeRows).toBeGreaterThanOrEqual(size.minimum);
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
