import { act, render, screen, waitFor, within } from "@testing-library/svelte";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { MockedFunction } from "vitest";
import type { IpcTransport } from "../lib/ipc/transport";
import { acquireKubernetesPodWatch } from "../lib/ipc/kubernetesPodWatchRegistry";
import PilotApp from "./PilotApp.svelte";

type User = ReturnType<typeof userEvent.setup>;

const TALOS_SESSION = {
  session_id: "talos-session-1",
  context_name: "synthetic-demo",
  endpoints: ["10.79.0.2"],
  nodes: ["10.79.0.4"],
  storage_mode: "session_only",
};

const KUBERNETES_SESSION = {
  session_id: "kube-session-7",
  context_label: "synthetic-kubernetes",
  storage_mode: "session_only",
};

const KUBERNETES_PODS = {
  session_id: KUBERNETES_SESSION.session_id,
  namespace: "workloads",
  resource_version: "rv-42",
  complete: true,
  items: [
    {
      name: "api-0",
      namespace: "workloads",
      uid: "uid-api-0",
      resource_version: "rv-42",
      phase: "Running",
      readiness: "ready",
    },
  ],
};

function createTransport(): {
  readonly transport: IpcTransport;
  readonly invoke: MockedFunction<IpcTransport["invoke"]>;
  readonly emitProbeEvent: (message: unknown) => void;
} {
  let probeHandler: ((message: unknown) => void) | undefined;
  const invoke = vi.fn<(command: string, args?: Record<string, unknown>) => Promise<unknown>>(
    async (command) => {
      if (command === "get_appearance_settings") {
        return { theme: "system", density: "comfortable" };
      }
      if (command === "get_credential_storage_status") {
        return { mode: "vault_unavailable" };
      }
      if (command === "use_session_only_storage") {
        return { mode: "session_only" };
      }
      if (command === "retry_persistent_storage") {
        return { mode: "persistent_with_session_only" };
      }
      if (command === "import_talosconfig") {
        return TALOS_SESSION;
      }
      if (command === "list_kubernetes_credentials") {
        return [
          {
            credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
            context_label: "synthetic-kubernetes",
            storage_mode: "session_only",
          },
        ];
      }
      if (command === "open_kubernetes_session") {
        return KUBERNETES_SESSION;
      }
      if (command === "list_kubernetes_pods") {
        return KUBERNETES_PODS;
      }
      if (
        command === "close_kubernetes_session" ||
        command === "stop_talos_probe" ||
        command === "close_talos_session"
      ) {
        return true;
      }
      return null;
    },
  );
  const transport: IpcTransport = {
    invoke,
    // The stream stays open until the test ends, as a followed status stream does.
    invokeChannel: async (_command, _args, onMessage) => {
      probeHandler = onMessage;
      return await new Promise<null>(() => undefined);
    },
  };
  return {
    transport,
    invoke,
    emitProbeEvent: (message) => {
      if (probeHandler === undefined) {
        throw new Error("the native probe channel was never opened");
      }
      probeHandler(message);
    },
  };
}

function statusBar(): HTMLElement {
  return screen.getByRole("contentinfo", { name: "Status bar" });
}

async function openView(user: User, name: string): Promise<void> {
  const navigation = screen.getByRole("navigation", { name: "Primary" });
  await user.click(within(navigation).getByRole("button", { name }));
}

/*
 * The menu is positioned by measuring layout, which jsdom does not perform, so
 * it stays `visibility: hidden` here and its items have no computed accessible
 * name. Items are therefore found by their text. Playwright covers the visible
 * menu, its keyboard path, and focus.
 */
async function openViewMenu(user: User): Promise<void> {
  await user.click(screen.getByText("View", { selector: "[role='menuitem']" }));
}

async function findViewMenuItem(label: string): Promise<HTMLElement> {
  return await screen.findByText(label, { selector: "[role='menuitemradio']" });
}

async function chooseFromViewMenu(user: User, label: string): Promise<void> {
  await openViewMenu(user);
  await user.click(await findViewMenuItem(label));
}

/** Resolves once the shell has rendered the storage mode loaded from the backend. */
async function loaded(): Promise<void> {
  await waitFor(() => {
    expect(statusBar()).toHaveTextContent("Credentials: vault unavailable");
  });
}

describe("appearance menu", () => {
  it("persists theme and density independently", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await loaded();

    await chooseFromViewMenu(user, "Dark");
    expect(invoke).toHaveBeenCalledWith("set_appearance_settings", {
      settings: { theme: "dark", density: "comfortable" },
    });
    await chooseFromViewMenu(user, "Compact");
    expect(invoke).toHaveBeenCalledWith("set_appearance_settings", {
      settings: { theme: "dark", density: "compact" },
    });
    expect(statusBar()).toHaveTextContent("Credentials: vault unavailable");
  });

  it("applies the saved theme and density to the document and removes them on unmount", async () => {
    const user = userEvent.setup();
    const view = render(PilotApp, { props: { transport: createTransport().transport } });
    await loaded();
    expect(document.documentElement).not.toHaveAttribute("data-mode");
    expect(document.documentElement).not.toHaveAttribute("data-density");

    await chooseFromViewMenu(user, "Dark");
    await waitFor(() => {
      expect(document.documentElement).toHaveAttribute("data-mode", "dark");
    });
    await chooseFromViewMenu(user, "Compact");
    await waitFor(() => {
      expect(document.documentElement).toHaveAttribute("data-density", "compact");
    });
    await chooseFromViewMenu(user, "System");
    await waitFor(() => {
      expect(document.documentElement).not.toHaveAttribute("data-mode");
    });
    expect(document.documentElement).toHaveAttribute("data-density", "compact");

    view.unmount();
    expect(document.documentElement).not.toHaveAttribute("data-density");
  });

  it("marks the choice in effect and associates a failed save with the menu", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await loaded();
    invoke.mockRejectedValueOnce({
      code: "STORAGE_UNAVAILABLE",
      action: "set_appearance_settings",
      target: null,
      retryable: true,
      message: "Local storage is unavailable.",
    });

    await chooseFromViewMenu(user, "Dark");
    await screen.findByText(/appearance settings could not be saved/i);

    expect(screen.getByText("View", { selector: "[role='menuitem']" })).toHaveAttribute(
      "aria-describedby",
      "appearance-error",
    );
    expect(document.documentElement).not.toHaveAttribute("data-mode");
    await openViewMenu(user);
    expect(await findViewMenuItem("System")).toHaveAttribute("aria-checked", "true");
    expect(await findViewMenuItem("Dark")).toHaveAttribute("aria-checked", "false");
  });

  it("keeps the choices readable but disabled in a browser without a transport", async () => {
    const user = userEvent.setup();
    render(PilotApp);

    await openViewMenu(user);
    expect(await findViewMenuItem("Dark")).toHaveAttribute("aria-disabled", "true");
    expect(await findViewMenuItem("System")).toHaveAttribute("aria-checked", "true");
    expect(statusBar()).toHaveTextContent("Credentials: desktop application only");
  });
});

describe("navigation and status bar", () => {
  it("explains a rejected watch with the applied target and a safe recovery step", async () => {
    const user = userEvent.setup();
    const { invoke } = createTransport();
    const original = invoke.getMockImplementation();
    invoke.mockImplementation(async (command, args) => {
      if (command === "open_kubernetes_pod_watch")
        throw {
          code: "KUBERNETES_UNAVAILABLE",
          action: command,
          target: null,
          retryable: true,
          message: "synthetic-secret-detail",
        };
      return await original?.(command, args);
    });
    render(PilotApp, { props: { transport: { invoke, invokeChannel: async () => "stopped" } } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, "workloads{Enter}");
    await screen.findByRole("row", { name: /api-0 Running ready/u });
    await user.click(screen.getByRole("button", { name: "Start live watch" }));
    await screen.findByRole("button", { name: "Reconnect live watch" });
    const message = screen.getByText("Warning").closest("[role='status']");
    expect(message).not.toBeNull();
    if (message === null) throw new Error("watch warning is missing");
    await user.clear(namespace);
    await user.type(namespace, "draft-only");
    const updatedMessage = screen.getByText("Warning").closest("[role='status']");
    expect(updatedMessage).not.toBeNull();
    expect(updatedMessage).toHaveTextContent(/synthetic-kubernetes/iu);
    expect(updatedMessage).toHaveTextContent(/workloads/iu);
    expect(updatedMessage).not.toHaveTextContent("draft-only");
    expect(updatedMessage).not.toHaveTextContent("synthetic-secret-detail");
    expect(message).toHaveTextContent(/watch/iu);
    expect(message).toHaveTextContent(/synthetic-kubernetes/iu);
    expect(message).toHaveTextContent(/workloads/iu);
    expect(message).toHaveTextContent(
      /unavailable|connection (?:failed|lost|refused)|could not connect/iu,
    );
    expect(message).toHaveTextContent(/retry|reconnect|try again|check/iu);
  });
  it.each([
    ["reconnect", "Home"],
    ["reconnect", "Workloads"],
    ["refocus", "Home"],
    ["refocus", "Workloads"],
  ] as const)(
    "does not retry a forbidden list on %s in %s until explicit submission",
    async (trigger, view) => {
      const user = userEvent.setup();
      const { transport, invoke } = createTransport();
      render(PilotApp, { props: { transport } });
      await openView(user, "Workloads");
      await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
      await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
      invoke.mockRejectedValueOnce({
        code: "KUBERNETES_FORBIDDEN",
        action: "list_kubernetes_pods",
        target: null,
        retryable: false,
        message: "Denied.",
      });
      await user.click(screen.getByRole("button", { name: "List Pods" }));
      await screen.findByRole("alert");
      if (view === "Home") await openView(user, "Home");
      if (trigger === "reconnect") {
        await act(async () => {
          window.dispatchEvent(new Event("offline"));
          window.dispatchEvent(new Event("online"));
        });
      } else {
        const visibility = vi.spyOn(document, "visibilityState", "get");
        try {
          await act(async () => {
            visibility.mockReturnValue("hidden");
            window.dispatchEvent(new Event("visibilitychange"));
            visibility.mockReturnValue("visible");
            window.dispatchEvent(new Event("visibilitychange"));
          });
        } finally {
          visibility.mockRestore();
        }
      }
      expect(
        invoke.mock.calls.filter(([command]) => command === "list_kubernetes_pods"),
      ).toHaveLength(1);
      if (view === "Home") await openView(user, "Workloads");
      expect(
        invoke.mock.calls.filter(([command]) => command === "list_kubernetes_pods"),
      ).toHaveLength(1);
      invoke.mockResolvedValueOnce({
        ...KUBERNETES_PODS,
        namespace: "default",
        items: KUBERNETES_PODS.items.map((pod) => ({ ...pod, namespace: "default" })),
      });
      await user.click(screen.getByRole("button", { name: "List Pods" }));
      await waitFor(() =>
        expect(
          invoke.mock.calls.filter(([command]) => command === "list_kubernetes_pods"),
        ).toHaveLength(2),
      );
      expect(await screen.findByRole("row", { name: /api-0 Running ready/u })).toBeInTheDocument();
    },
  );
  it("keeps the replacement query stopped when the old watch stop rejects late", async () => {
    const user = userEvent.setup();
    const { invoke } = createTransport();
    const original = invoke.getMockImplementation();
    let handler: ((message: unknown) => void) | undefined;
    let rejectStop: ((reason: unknown) => void) | undefined;
    let finish: ((value: unknown) => void) | undefined;
    invoke.mockImplementation(async (command, args) => {
      if (command === "list_kubernetes_pods")
        return {
          ...KUBERNETES_PODS,
          namespace: args?.["namespace"],
          items: [
            {
              ...KUBERNETES_PODS.items[0],
              namespace: args?.["namespace"],
              name: "replacement-pod",
            },
          ],
        };
      if (command === "open_kubernetes_pod_watch")
        return { session_id: KUBERNETES_SESSION.session_id, subscription_id: "kube-watch-1" };
      if (command === "acknowledge_kubernetes_pod_watch") return true;
      if (command === "stop_kubernetes_pod_watch")
        return await new Promise((_resolve, reject) => {
          rejectStop = reject;
        });
      return await original?.(command, args);
    });
    const transport: IpcTransport = {
      invoke,
      invokeChannel: async (_command, _args, callback) => {
        handler = callback;
        return await new Promise((resolve) => {
          finish = resolve;
        });
      },
    };
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, "workloads{Enter}");
    await screen.findByRole("row", { name: /replacement-pod Running ready/u });
    await user.click(screen.getByRole("button", { name: "Start live watch" }));
    await waitFor(() => expect(handler).toBeTypeOf("function"));
    const send = async (sequence: string, change: string): Promise<void> => {
      if (handler === undefined) throw new Error("watch channel did not open");
      handler({
        session_id: KUBERNETES_SESSION.session_id,
        subscription_id: "kube-watch-1",
        generation: "1",
        sequence,
        change,
        items: [],
        pod: null,
        uid: null,
        name: null,
      });
      await waitFor(() =>
        expect(invoke).toHaveBeenCalledWith(
          "acknowledge_kubernetes_pod_watch",
          expect.objectContaining({ sequence }),
        ),
      );
    };
    await send("1", "snapshot_begin");
    await send("2", "snapshot_complete");
    await screen.findByText("Live Pod updates are current.");
    await user.clear(namespace);
    await user.type(namespace, "replacement{Enter}");
    await screen.findByRole("row", { name: /replacement-pod Running ready/u });
    await waitFor(() => expect(rejectStop).toBeTypeOf("function"));
    await act(async () => {
      rejectStop?.(new Error("synthetic stop failure"));
    });
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Start live watch" })).toBeEnabled(),
    );
    expect(screen.queryByRole("button", { name: "Reconnect live watch" })).not.toBeInTheDocument();
    expect(screen.getByRole("row", { name: /replacement-pod Running ready/u })).toBeInTheDocument();
    expect(statusBar()).toHaveTextContent("namespace replacement");
    finish?.("stopped");
  });
  it("explains a rejected session with its context and a safe recovery step", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    invoke.mockRejectedValueOnce({
      code: "KUBERNETES_UNAVAILABLE",
      action: "open_kubernetes_session",
      target: null,
      retryable: true,
      message: "synthetic-secret-detail",
    });
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/open|session/iu);
    expect(alert).toHaveTextContent(/synthetic-kubernetes/iu);
    expect(alert).toHaveTextContent(/unavailable|connect/iu);
    expect(alert).toHaveTextContent(/retry|try again|check/iu);
    expect(alert).not.toHaveTextContent("synthetic-secret-detail");
    expect(alert).not.toHaveTextContent("kubecred-AAAAAAAAAAAAAAAAAAAAAA");
  });
  it("explains an unavailable Pod list without following the draft or revealing raw details", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, "workloads");
    invoke.mockRejectedValueOnce({
      code: "KUBERNETES_UNAVAILABLE",
      action: "list_kubernetes_pods",
      target: null,
      retryable: true,
      message: "synthetic-secret-detail",
    });
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    const alert = await screen.findByRole("alert");
    await user.clear(namespace);
    await user.type(namespace, "draft-only");
    const updatedAlert = screen.getByRole("alert");
    expect(updatedAlert).toHaveTextContent(/synthetic-kubernetes/iu);
    expect(updatedAlert).toHaveTextContent(/workloads/iu);
    expect(updatedAlert).not.toHaveTextContent("draft-only");
    expect(updatedAlert).not.toHaveTextContent("synthetic-secret-detail");
    expect(alert).toHaveTextContent(/list.*pod|pod.*list/iu);
    expect(alert).toHaveTextContent(/synthetic-kubernetes/iu);
    expect(alert).toHaveTextContent(/workloads/iu);
    expect(alert).toHaveTextContent(/unavailable|connect/iu);
    expect(alert).toHaveTextContent(/retry|try again|check/iu);
  });
  it("shows an open context without claiming the initial draft was applied", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    expect(statusBar()).toHaveTextContent("synthetic-kubernetes");
    expect(statusBar()).not.toHaveTextContent("namespace default");
    expect(statusBar()).not.toHaveTextContent("kube-session-7");
    expect(invoke).not.toHaveBeenCalledWith("list_kubernetes_pods", expect.anything());
    await openView(user, "Home");
    expect(statusBar()).toHaveTextContent("synthetic-kubernetes");
    expect(statusBar()).not.toHaveTextContent("namespace default");
  });
  it("keeps the applied namespace while editing", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, "workloads");
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    await screen.findByRole("row", { name: /api-0 Running ready/u });
    invoke.mockClear();
    await user.clear(namespace);
    await user.type(namespace, "other");
    expect(statusBar()).toHaveTextContent("namespace workloads");
    expect(screen.getByRole("heading", { name: /workloads/u })).toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith("list_kubernetes_pods", expect.anything());
  });

  it("keeps live rows and identity together when the namespace draft changes", async () => {
    const user = userEvent.setup();
    const { invoke } = createTransport();
    const original = invoke.getMockImplementation();
    let handler: ((message: unknown) => void) | undefined;
    let finish: ((value: unknown) => void) | undefined;
    invoke.mockImplementation(async (command, args) => {
      if (command === "open_kubernetes_pod_watch")
        return { session_id: KUBERNETES_SESSION.session_id, subscription_id: "kube-watch-1" };
      if (command === "acknowledge_kubernetes_pod_watch") return true;
      if (command === "stop_kubernetes_pod_watch") {
        finish?.("stopped");
        return true;
      }
      return await original?.(command, args);
    });
    const transport: IpcTransport = {
      invoke,
      invokeChannel: async (_command, _args, onMessage) => {
        handler = onMessage;
        return await new Promise((resolve) => {
          finish = resolve;
        });
      },
    };
    const view = render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, "workloads");
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    await screen.findByRole("row", { name: /api-0 Running ready/u });
    await user.click(screen.getByRole("button", { name: "Start live watch" }));
    await waitFor(() => expect(handler).toBeTypeOf("function"));
    const send = async (
      sequence: string,
      change: string,
      items: unknown[],
      pod: unknown = null,
    ): Promise<void> => {
      if (handler === undefined) throw new Error("watch channel did not open");
      handler({
        session_id: KUBERNETES_SESSION.session_id,
        subscription_id: "kube-watch-1",
        generation: "1",
        sequence,
        change,
        items,
        pod,
        uid: null,
        name: null,
      });
      await waitFor(() =>
        expect(invoke).toHaveBeenCalledWith(
          "acknowledge_kubernetes_pod_watch",
          expect.objectContaining({ sequence }),
        ),
      );
    };
    await send("1", "snapshot_begin", []);
    await send("2", "snapshot_batch", KUBERNETES_PODS.items);
    await send("3", "snapshot_complete", []);
    await screen.findByText("Live Pod updates are current.");
    invoke.mockClear();
    await user.clear(namespace);
    await user.type(namespace, "draft-only");
    await send("4", "upsert", [], {
      ...KUBERNETES_PODS.items[0],
      name: "updated-api",
      uid: "uid-updated",
      resource_version: "rv-43",
    });
    expect(
      await screen.findByRole("row", { name: /updated-api Running ready/u }),
    ).toBeInTheDocument();
    expect(screen.getByText("Live Pod updates are current.")).toBeInTheDocument();
    expect(statusBar()).toHaveTextContent("namespace workloads");
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("workloads");
    for (const command of [
      "list_kubernetes_pods",
      "open_kubernetes_pod_watch",
      "stop_kubernetes_pod_watch",
    ]) {
      expect(invoke).not.toHaveBeenCalledWith(command, expect.anything());
    }
    view.unmount();
  });

  it("does not resurrect a deleted live Pod when returning to Workloads", async () => {
    const user = userEvent.setup();
    const { invoke } = createTransport();
    const original = invoke.getMockImplementation();
    let handler: ((message: unknown) => void) | undefined;
    let finish: ((value: unknown) => void) | undefined;
    invoke.mockImplementation(async (command, args) => {
      if (command === "open_kubernetes_pod_watch")
        return { session_id: KUBERNETES_SESSION.session_id, subscription_id: "kube-watch-1" };
      if (command === "acknowledge_kubernetes_pod_watch") return true;
      if (command === "stop_kubernetes_pod_watch") {
        finish?.("stopped");
        return true;
      }
      return await original?.(command, args);
    });
    const transport: IpcTransport = {
      invoke,
      invokeChannel: async (_command, _args, callback) => {
        handler = callback;
        return await new Promise((resolve) => {
          finish = resolve;
        });
      },
    };
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, "workloads");
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    await screen.findByRole("row", { name: /api-0 Running ready/u });
    await user.click(screen.getByRole("button", { name: "Start live watch" }));
    await waitFor(() => expect(handler).toBeTypeOf("function"));
    const send = async (
      sequence: string,
      change: string,
      items: unknown[] = [],
      uid: string | null = null,
    ): Promise<void> => {
      if (handler === undefined) throw new Error("watch channel did not open");
      handler({
        session_id: KUBERNETES_SESSION.session_id,
        subscription_id: "kube-watch-1",
        generation: "1",
        sequence,
        change,
        items,
        pod: null,
        uid,
        name: uid === null ? null : "api-0",
      });
      await waitFor(() =>
        expect(invoke).toHaveBeenCalledWith(
          "acknowledge_kubernetes_pod_watch",
          expect.objectContaining({ sequence }),
        ),
      );
    };
    await send("1", "snapshot_begin");
    await send("2", "snapshot_batch", KUBERNETES_PODS.items);
    await send("3", "snapshot_complete");
    await send("4", "delete", [], "uid-api-0");
    await waitFor(() =>
      expect(screen.queryByRole("row", { name: /api-0 Running ready/u })).not.toBeInTheDocument(),
    );
    await openView(user, "Home");
    await openView(user, "Workloads");
    await screen.findByText("Live Pod updates are current.");
    expect(
      invoke.mock.calls.filter(([command]) => command === "list_kubernetes_pods"),
    ).toHaveLength(1);
    await waitFor(() =>
      expect(screen.queryByRole("row", { name: /api-0 Running ready/u })).not.toBeInTheDocument(),
    );
    expect(invoke).not.toHaveBeenCalledWith("stop_kubernetes_pod_watch", expect.anything());
  });

  it("retains ownership when a late watch stop fails after Enter applies a new namespace", async () => {
    const user = userEvent.setup();
    const { invoke } = createTransport();
    const original = invoke.getMockImplementation();
    let resolveOpen: ((value: unknown) => void) | undefined;
    const finishStreams: ((value: unknown) => void)[] = [];
    let opens = 0;
    let failStop = true;
    let oldChannelEnded = false;
    let openedBeforeOldEnded = false;
    let returnedBeforeOldEnded = false;
    invoke.mockImplementation(async (command, args) => {
      if (command === "list_kubernetes_pods")
        return { ...KUBERNETES_PODS, namespace: args?.["namespace"], items: [] };
      if (command === "open_kubernetes_pod_watch") {
        opens += 1;
        if (opens > 1 && !oldChannelEnded) openedBeforeOldEnded = true;
        if (opens === 1)
          return await new Promise((resolve) => {
            resolveOpen = resolve;
          });
        return { session_id: KUBERNETES_SESSION.session_id, subscription_id: "kube-watch-2" };
      }
      if (command === "stop_kubernetes_pod_watch") {
        if (failStop) throw new Error("synthetic stop failure");
        for (const finish of finishStreams) finish("stopped");
        return true;
      }
      return await original?.(command, args);
    });
    const transport: IpcTransport = {
      invoke,
      invokeChannel: async () =>
        await new Promise((resolve) => {
          finishStreams.push(resolve);
        }),
    };
    const view = render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, "workloads{Enter}");
    await screen.findByText("No Pods were found in this namespace.");
    await user.click(screen.getByRole("button", { name: "Start live watch" }));
    await waitFor(() => expect(resolveOpen).toBeTypeOf("function"));
    await user.clear(namespace);
    await user.type(namespace, "replacement{Enter}");
    await waitFor(() => expect(statusBar()).toHaveTextContent("namespace replacement"));
    resolveOpen?.({ session_id: KUBERNETES_SESSION.session_id, subscription_id: "kube-watch-1" });
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith(
        "stop_kubernetes_pod_watch",
        expect.objectContaining({ subscriptionId: "kube-watch-1" }),
      ),
    );
    const reacquire = acquireKubernetesPodWatch(
      transport,
      {
        sessionId: KUBERNETES_SESSION.session_id,
        namespace: "workloads",
        labelSelector: null,
        fieldSelector: null,
      },
      () => undefined,
    ).then((lease) => {
      returnedBeforeOldEnded = !oldChannelEnded;
      return lease;
    });
    await Promise.resolve();
    await Promise.resolve();
    const opensWhileOldActive = opens;
    expect(statusBar()).toHaveTextContent("namespace replacement");
    expect(statusBar()).not.toHaveTextContent("namespace workloads");
    failStop = false;
    expect(finishStreams[0]).toBeTypeOf("function");
    oldChannelEnded = true;
    finishStreams[0]?.("stopped");
    const lease = await reacquire;
    const nextSubscription = lease.identity.subscription_id;
    await lease.release();
    view.unmount();
    expect(openedBeforeOldEnded).toBe(false);
    expect(returnedBeforeOldEnded).toBe(false);
    expect(nextSubscription).toBe("kube-watch-2");
    expect(opensWhileOldActive).toBe(1);
  });

  it("restores the initial namespace on Escape without listing", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, "other{Escape}");
    expect(namespace).toHaveValue("default");
    expect(namespace).toHaveFocus();
    expect(invoke).not.toHaveBeenCalledWith("list_kubernetes_pods", expect.anything());
  });

  it("restores the submitted fields on Escape without issuing another list", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    const label = screen.getByRole("textbox", { name: "Label selector (optional)" });
    const field = screen.getByRole("textbox", { name: "Field selector (optional)" });
    await user.clear(namespace);
    await user.type(namespace, "workloads");
    await user.type(label, "app=api");
    await user.type(field, "status.phase=Running");
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    await screen.findByRole("row", { name: /api-0 Running ready/u });
    invoke.mockClear();
    await user.clear(namespace);
    await user.type(namespace, "other");
    await user.clear(label);
    await user.type(label, "app=other");
    await user.clear(field);
    await user.type(field, "metadata.name=other{Escape}");
    expect(namespace).toHaveValue("workloads");
    expect(label).toHaveValue("app=api");
    expect(field).toHaveValue("status.phase=Running");
    expect(field).toHaveFocus();
    expect(invoke).not.toHaveBeenCalledWith("list_kubernetes_pods", expect.anything());
  });

  it.each(["Namespace", "Label selector (optional)", "Field selector (optional)"])(
    "submits the draft once with Enter in %s",
    async (field) => {
      const user = userEvent.setup();
      const { transport, invoke } = createTransport();
      render(PilotApp, { props: { transport } });
      await openView(user, "Workloads");
      await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
      await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
      const namespace = screen.getByRole("textbox", { name: "Namespace" });
      await user.clear(namespace);
      await user.type(namespace, " workloads ");
      await user.click(screen.getByRole("textbox", { name: field }));
      await user.keyboard("{Enter}");
      await waitFor(() =>
        expect(invoke).toHaveBeenCalledWith("list_kubernetes_pods", {
          sessionId: KUBERNETES_SESSION.session_id,
          namespace: "workloads",
          labelSelector: null,
          fieldSelector: null,
        }),
      );
      expect(
        invoke.mock.calls.filter(([command]) => command === "list_kubernetes_pods"),
      ).toHaveLength(1);
    },
  );

  it("refreshes the same applied query when the list button is pressed again", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, " workloads ");
    const list = screen.getByRole("button", { name: "List Pods" });
    await user.click(list);
    await screen.findByRole("row", { name: /api-0 Running ready/u });
    await user.click(list);
    await waitFor(() =>
      expect(
        invoke.mock.calls.filter(([command]) => command === "list_kubernetes_pods"),
      ).toHaveLength(2),
    );
    const calls = invoke.mock.calls.filter(([command]) => command === "list_kubernetes_pods");
    expect(calls[0]?.[1]).toEqual(calls[1]?.[1]);
    expect(calls[0]?.[1]).toEqual({
      sessionId: KUBERNETES_SESSION.session_id,
      namespace: "workloads",
      labelSelector: null,
      fieldSelector: null,
    });
  });
  it("opens on Home and shows one view at a time", async () => {
    const user = userEvent.setup();
    render(PilotApp, { props: { transport: createTransport().transport } });
    const navigation = screen.getByRole("navigation", { name: "Primary" });

    expect(screen.getByRole("heading", { level: 1, name: "Home" })).toBeInTheDocument();
    expect(screen.getByText("No clusters connected")).toBeInTheDocument();
    expect(statusBar()).toHaveTextContent("Kubernetes: no session");
    expect(within(navigation).getByRole("button", { name: "Home" })).toHaveAttribute(
      "aria-current",
      "page",
    );

    await openView(user, "Settings");
    expect(screen.getByRole("heading", { level: 1, name: "Settings" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 2, name: "Credentials" })).toBeInTheDocument();
    expect(screen.queryByText("No clusters connected")).not.toBeInTheDocument();
    expect(within(navigation).getByRole("button", { name: "Settings" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    expect(within(navigation).getByRole("button", { name: "Home" })).not.toHaveAttribute(
      "aria-current",
    );
  });

  it("names the cluster, Talos, and credential context in the status bar", async () => {
    render(PilotApp, { props: { transport: createTransport().transport } });
    await loaded();

    expect(statusBar()).toHaveTextContent("Cluster: none connected");
    expect(statusBar()).toHaveTextContent("Talos: no context");
  });

  it("reports a failed settings load from every view, once", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    invoke.mockRejectedValueOnce({
      code: "STORAGE_UNAVAILABLE",
      action: "get_appearance_settings",
      target: null,
      retryable: true,
      message: "Local storage is unavailable.",
    });
    render(PilotApp, { props: { transport } });

    expect(await screen.findByRole("alert")).toHaveTextContent("Local storage is unavailable.");
    expect(screen.getByRole("heading", { level: 1, name: "Home" })).toBeInTheDocument();
    expect(statusBar()).toHaveTextContent("Credentials: status not loaded");

    await openView(user, "Settings");
    expect(screen.getAllByText("Local storage is unavailable.")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Import kubeconfig" })).toBeDisabled();
    expect(screen.queryByText(/available in the native desktop application/i)).toBeNull();
  });

  it("keeps the Talos context and its running probe when another view opens", async () => {
    const user = userEvent.setup();
    const { transport, invoke, emitProbeEvent } = createTransport();
    render(PilotApp, { props: { transport } });

    await openView(user, "Talos");
    await user.click(screen.getByRole("button", { name: "Import Talos config" }));
    await user.click(await screen.findByRole("button", { name: "Start read probe" }));
    emitProbeEvent({
      session_id: TALOS_SESSION.session_id,
      state: "healthy",
      version: "v1.14.1",
      stage: "running",
      ready: true,
      deleted: false,
      sequence: "0",
      generation: "1",
      snapshot: true,
    });
    await screen.findByText("Talos: healthy");

    await openView(user, "Home");
    expect(statusBar()).toHaveTextContent(
      "Talos: synthetic-demo (session-only) · 10.79.0.4 · healthy",
    );
    expect(invoke).not.toHaveBeenCalledWith("stop_talos_probe", expect.anything());
    expect(invoke).not.toHaveBeenCalledWith("close_talos_session", expect.anything());

    await openView(user, "Talos");
    expect(screen.getByText("Talos: healthy")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Stop stream" })).toBeEnabled();
  });

  it("opens a saved Kubernetes context and lists Pods in the chosen namespace", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");

    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await screen.findByRole("combobox", { name: "Saved Kubernetes context" });
    await user.click(screen.getByRole("button", { name: "Open Kubernetes session" }));
    expect(await screen.findByText("synthetic-kubernetes")).toBeInTheDocument();
    expect(screen.queryAllByText(/kube-session-7/u)).toHaveLength(0);
    expect(
      [...document.querySelectorAll("[title], [aria-label]")].some((element) =>
        [element.getAttribute("title"), element.getAttribute("aria-label")].some((value) =>
          value?.includes("kube-session-7"),
        ),
      ),
    ).toBe(false);

    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, "workloads");
    await user.type(screen.getByRole("textbox", { name: "Label selector (optional)" }), "app=web");
    await user.type(
      screen.getByRole("textbox", { name: "Field selector (optional)" }),
      "status.phase=Running",
    );
    await user.click(screen.getByRole("button", { name: "List Pods" }));

    expect(await screen.findByRole("row", { name: /api-0 Running ready/u })).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith("list_kubernetes_pods", {
      sessionId: KUBERNETES_SESSION.session_id,
      namespace: "workloads",
      labelSelector: "app=web",
      fieldSelector: "status.phase=Running",
    });
    expect(statusBar()).toHaveTextContent("Kubernetes: synthetic-kubernetes · namespace workloads");
  });

  it("distinguishes unauthorized and forbidden Pod list results", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));

    invoke.mockRejectedValueOnce({
      code: "KUBERNETES_UNAUTHORIZED",
      action: "list_kubernetes_pods",
      target: null,
      retryable: false,
      message: "The Kubernetes API server rejected the credential.",
    });
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/rejected.*credential/iu);

    invoke.mockRejectedValueOnce({
      code: "KUBERNETES_FORBIDDEN",
      action: "list_kubernetes_pods",
      target: null,
      retryable: false,
      message: "The Kubernetes API server denied the request for this credential.",
    });
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/denied|forbidden|lacks/iu);
  });

  it("keeps a forbidden error tied to the applied context and offers a next step", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, "workloads");
    invoke.mockRejectedValueOnce({
      code: "KUBERNETES_FORBIDDEN",
      action: "list_kubernetes_pods",
      target: null,
      retryable: false,
      message: "The Kubernetes API server denied the request for this credential.",
    });
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/synthetic-kubernetes/u);
    expect(alert).toHaveTextContent(/workloads/u);
    expect(alert).toHaveTextContent(/pod/iu);
    expect(alert).toHaveTextContent(/namespace|credential/iu);
    expect(alert).toHaveTextContent(/another|different|choose|try/iu);
    await user.clear(namespace);
    await user.type(namespace, "draft-only");
    expect(alert).not.toHaveTextContent("draft-only");
    expect(alert).not.toHaveTextContent("kube-session-7");
    expect(
      invoke.mock.calls.filter(([command]) => command === "list_kubernetes_pods"),
    ).toHaveLength(1);
  });

  it("renders empty and unsupported Pod list outcomes as separate states", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    let returnEmpty = true;
    let returnUnsupported = false;
    const defaultInvoke = invoke.getMockImplementation();
    invoke.mockImplementation(async (command, args) => {
      if (command === "list_kubernetes_pods" && returnEmpty) {
        return { ...KUBERNETES_PODS, namespace: "default", items: [] };
      }
      if (command === "list_kubernetes_pods" && returnUnsupported) {
        throw {
          code: "KUBERNETES_API_UNSUPPORTED",
          action: "list_kubernetes_pods",
          target: null,
          retryable: false,
          message: "This Kubernetes API server does not provide the Pod list API.",
        };
      }
      return await defaultInvoke?.(command, args);
    });
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));

    await user.click(screen.getByRole("button", { name: "List Pods" }));
    expect(await screen.findByText("No Pods were found in this namespace.")).toBeInTheDocument();

    returnEmpty = false;
    returnUnsupported = true;
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/unsupported|does not provide/iu);
  });

  it("marks an incomplete Pod result as partial and prevents starting a watch", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    const original = invoke.getMockImplementation();
    invoke.mockImplementation(async (command, args) => {
      if (command === "list_kubernetes_pods")
        return {
          ...KUBERNETES_PODS,
          namespace: "default",
          complete: false,
          items: KUBERNETES_PODS.items.map((pod) => ({ ...pod, namespace: "default" })),
        };
      return await original?.(command, args);
    });
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    expect(await screen.findByText(/partial/iu)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Start live watch" })).toBeDisabled();
    expect(invoke).not.toHaveBeenCalledWith("open_kubernetes_pod_watch", expect.anything());
  });

  it("does not display a late response after a Kubernetes session is replaced", async () => {
    const user = userEvent.setup();
    let finishOldRequest: ((value: typeof KUBERNETES_PODS) => void) | undefined;
    let openedSessions = 0;
    const invoke = vi.fn<(command: string, args?: Record<string, unknown>) => Promise<unknown>>(
      async (command, args) => {
        if (command === "get_appearance_settings") {
          return { theme: "system", density: "comfortable" };
        }
        if (command === "get_credential_storage_status") {
          return { mode: "session_only" };
        }
        if (command === "list_kubernetes_credentials") {
          return [
            {
              credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
              context_label: "first-context",
              storage_mode: "session_only",
            },
            {
              credential_handle: "kubecred-BBBBBBBBBBBBBBBBBBBBBB",
              context_label: "second-context",
              storage_mode: "session_only",
            },
          ];
        }
        if (command === "open_kubernetes_session") {
          openedSessions += 1;
          return {
            session_id: `kube-session-${openedSessions}`,
            context_label: openedSessions === 1 ? "first-context" : "second-context",
            storage_mode: "session_only",
          };
        }
        if (command === "list_kubernetes_pods") {
          if (args?.sessionId === "kube-session-1") {
            return await new Promise<typeof KUBERNETES_PODS>((resolve) => {
              finishOldRequest = resolve;
            });
          }
          return {
            ...KUBERNETES_PODS,
            session_id: "kube-session-2",
            namespace: "default",
            items: [
              {
                name: "second-session-pod",
                namespace: "default",
                uid: "uid-second-session-pod",
                resource_version: "rv-42",
                phase: "Running",
                readiness: "ready",
              },
            ],
          };
        }
        return true;
      },
    );
    const transport: IpcTransport = { invoke };
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    await vi.waitFor(() => {
      expect(finishOldRequest).toBeTypeOf("function");
    });

    await user.click(screen.getByRole("button", { name: "Close Kubernetes session" }));
    await user.click(screen.getByRole("combobox", { name: "Saved Kubernetes context" }));
    await user.click(await screen.findByText(/second-context/u, { selector: "[role='option']" }));
    await user.click(screen.getByRole("button", { name: "Open Kubernetes session" }));
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    expect(await screen.findByText("second-session-pod")).toBeInTheDocument();

    finishOldRequest?.({
      ...KUBERNETES_PODS,
      session_id: "kube-session-1",
      items: [
        {
          name: "late-first-session-pod",
          namespace: "workloads",
          uid: "uid-late-first-session-pod",
          resource_version: "rv-42",
          phase: "Running",
          readiness: "ready",
        },
      ],
    });
    await waitFor(() => {
      expect(screen.queryByText("late-first-session-pod")).not.toBeInTheDocument();
      expect(screen.getByText("second-session-pod")).toBeInTheDocument();
      expect(statusBar()).toHaveTextContent("second-context");
      expect(statusBar()).not.toHaveTextContent("kube-session-2");
    });
  });

  it("discards a late Pod snapshot after the namespace query changes", async () => {
    const user = userEvent.setup();
    let finishFirst: ((value: typeof KUBERNETES_PODS) => void) | undefined;
    const { transport, invoke } = createTransport();
    invoke.mockImplementation(async (command, args) => {
      if (command === "get_appearance_settings") {
        return { theme: "system", density: "comfortable" };
      }
      if (command === "get_credential_storage_status") {
        return { mode: "vault_unavailable" };
      }
      if (command === "list_kubernetes_credentials") {
        return [
          {
            credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
            context_label: "synthetic-kubernetes",
            storage_mode: "session_only",
          },
        ];
      }
      if (command === "open_kubernetes_session") {
        return KUBERNETES_SESSION;
      }
      if (command === "list_kubernetes_pods") {
        const request = args as { namespace: string } | undefined;
        if (request?.namespace === "first") {
          return await new Promise<typeof KUBERNETES_PODS>((resolve) => {
            finishFirst = resolve;
          });
        }
        return {
          ...KUBERNETES_PODS,
          namespace: "second",
          items: [
            {
              name: "second-context-pod",
              namespace: "second",
              uid: "uid-second-context-pod",
              resource_version: "rv-42",
              phase: "Running",
              readiness: "ready",
            },
          ],
        };
      }
      return true;
    });
    render(PilotApp, { props: { transport } });
    await openView(user, "Workloads");
    await user.click(screen.getByRole("button", { name: "Load saved contexts" }));
    await user.click(await screen.findByRole("button", { name: "Open Kubernetes session" }));

    const namespace = screen.getByRole("textbox", { name: "Namespace" });
    await user.clear(namespace);
    await user.type(namespace, "first");
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    await vi.waitFor(() => expect(finishFirst).toBeTypeOf("function"));

    await user.clear(namespace);
    await user.type(namespace, "second");
    await user.click(screen.getByRole("button", { name: "List Pods" }));
    expect(await screen.findByText("second-context-pod")).toBeInTheDocument();

    finishFirst?.({
      ...KUBERNETES_PODS,
      namespace: "first",
      items: [
        {
          name: "late-first-pod",
          namespace: "first",
          uid: "uid-late-first-pod",
          resource_version: "rv-42",
          phase: "Running",
          readiness: "ready",
        },
      ],
    });
    await waitFor(() => {
      expect(screen.queryByText("late-first-pod")).not.toBeInTheDocument();
      expect(screen.getByText("second-context-pod")).toBeInTheDocument();
    });
  });

  it("cancels the probe and closes the Talos session when the shell unmounts", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    const view = render(PilotApp, { props: { transport } });

    await openView(user, "Talos");
    await user.click(screen.getByRole("button", { name: "Import Talos config" }));
    await user.click(await screen.findByRole("button", { name: "Start read probe" }));
    await screen.findByText("Talos: connecting");

    view.unmount();
    await vi.waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("stop_talos_probe", {
        sessionId: TALOS_SESSION.session_id,
      });
      expect(invoke).toHaveBeenCalledWith("close_talos_session", {
        sessionId: TALOS_SESSION.session_id,
      });
    });
  });
});

describe("credential settings", () => {
  it("shows session-only operation after the explicit choice", async () => {
    const user = userEvent.setup();
    render(PilotApp, { props: { transport: createTransport().transport } });
    await openView(user, "Settings");
    await user.click(await screen.findByRole("button", { name: "Use session-only storage" }));

    expect(
      await screen.findByText(/credentials remain in memory until the application exits/i),
    ).toBeInTheDocument();
    expect(statusBar()).toHaveTextContent("Credentials: session-only");
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Import kubeconfig" })).toBeEnabled();
    });
  });

  it("keeps earlier session credentials visibly distinct after vault retry", async () => {
    const user = userEvent.setup();
    render(PilotApp, { props: { transport: createTransport().transport } });
    await openView(user, "Settings");
    await user.click(await screen.findByRole("button", { name: "Use session-only storage" }));
    await user.click(await screen.findByRole("button", { name: "Retry operating system vault" }));

    expect(
      await screen.findByText(/earlier session-only credentials remain in memory until exit/i),
    ).toBeInTheDocument();
    await chooseFromViewMenu(user, "Dark");
    expect(
      screen.getByText(/earlier session-only credentials remain in memory until exit/i),
    ).toBeInTheDocument();
    expect(statusBar()).toHaveTextContent(
      "Credentials: operating system vault, earlier session-only credentials in memory",
    );
  });

  it("associates import errors with the import action", async () => {
    const user = userEvent.setup();
    const { transport, invoke } = createTransport();
    render(PilotApp, { props: { transport } });
    await openView(user, "Settings");
    await user.click(await screen.findByRole("button", { name: "Use session-only storage" }));
    invoke.mockRejectedValueOnce({
      code: "IMPORT_EXEC_AUTH_UNSUPPORTED",
      action: "import_kubeconfig",
      target: null,
      retryable: false,
      message: "Kubeconfig exec authentication is not supported.",
    });
    await user.click(screen.getByRole("button", { name: "Import kubeconfig" }));
    await screen.findByText(/kubeconfig could not be imported/i);
    expect(screen.getByRole("button", { name: "Import kubeconfig" })).toHaveAttribute(
      "aria-describedby",
      "credential-action-error",
    );
  });

  it("keeps native storage actions disabled in a browser without an explicit test transport", async () => {
    const user = userEvent.setup();
    render(PilotApp);
    await openView(user, "Settings");
    expect(screen.getByRole("button", { name: "Import kubeconfig" })).toBeDisabled();
    expect(screen.getByText(/available in the native desktop application/i)).toBeInTheDocument();
  });
});
