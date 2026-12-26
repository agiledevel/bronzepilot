import { beforeEach, describe, expect, it, vi } from "vitest";
import type { IpcTransport } from "../ipc/transport";
import * as watchRegistry from "../ipc/kubernetesPodWatchRegistry";
import { KubernetesWorkloadsState } from "./kubernetesWorkloads.svelte";

describe("Kubernetes workload watch state", () => {
  it("does not dispatch a superseded reconnect after the previous channel ends", async () => {
    const acquisitions = vi.spyOn(watchRegistry, "acquireKubernetesPodWatch");
    let handler: ((message: unknown) => void) | undefined;
    let finish: ((value: unknown) => void) | undefined;
    const invoke = vi.fn<IpcTransport["invoke"]>(async (command, args) => {
      switch (command) {
        case "list_kubernetes_credentials":
          return [
            {
              credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
              context_label: "synthetic",
              storage_mode: "session_only",
            },
          ];
        case "open_kubernetes_session":
          return {
            session_id: "kube-session-7",
            context_label: "synthetic",
            storage_mode: "session_only",
          };
        case "list_kubernetes_pods":
          return { ...snapshot, namespace: args?.["namespace"], items: [] };
        case "open_kubernetes_pod_watch":
          return { session_id: "kube-session-7", subscription_id: "kube-watch-1" };
        case "acknowledge_kubernetes_pod_watch":
          return true;
        case "stop_kubernetes_pod_watch":
          throw new Error("synthetic stop failure");
        default:
          return true;
      }
    });
    const state = new KubernetesWorkloadsState({
      invoke,
      invokeChannel: async (_command, _args, callback) => {
        handler = callback;
        return await new Promise((resolve) => {
          finish = resolve;
        });
      },
    });
    await state.loadCredentials();
    await state.openSession();
    state.namespace = "workloads";
    state.listPods();
    const query = state.queryOptions();
    if (query.enabled) await query.queryFn({ queryKey: query.queryKey });
    const first = state.startWatch();
    await vi.waitFor(() => expect(handler).toBeTypeOf("function"));
    handler?.(watchEvent("1", "1", "snapshot_begin"));
    await vi.waitFor(() =>
      expect(invoke).toHaveBeenCalledWith(
        "acknowledge_kubernetes_pod_watch",
        expect.objectContaining({ sequence: "1" }),
      ),
    );
    handler?.(watchEvent("1", "2", "snapshot_complete"));
    await vi.waitFor(() => expect(state.watchStatus).toBe("live"));
    await state.stopWatch();
    const reconnect = state.startWatch();
    await vi.waitFor(() => expect(acquisitions).toHaveBeenCalledTimes(2));
    state.namespace = "replacement";
    state.listPods();
    finish?.("stopped");
    await Promise.all([first, reconnect]);
    expect(
      invoke.mock.calls.filter(([command]) => command === "open_kubernetes_pod_watch"),
    ).toHaveLength(1);
    await state.closeSession();
  });
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it.each(["namespace", "labelSelector", "fieldSelector"] as const)(
    "keeps the live applied watch when editing %s",
    async (field) => {
      let handler: ((message: unknown) => void) | undefined;
      let finish: ((value: unknown) => void) | undefined;
      const invoke = vi.fn<IpcTransport["invoke"]>(async (command) => {
        switch (command) {
          case "list_kubernetes_credentials":
            return [
              {
                credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
                context_label: "synthetic",
                storage_mode: "session_only",
              },
            ];
          case "open_kubernetes_session":
            return {
              session_id: "kube-session-7",
              context_label: "synthetic",
              storage_mode: "session_only",
            };
          case "list_kubernetes_pods":
            return { ...snapshot, items: [pod("api", "uid-old", "rv-1")] };
          case "open_kubernetes_pod_watch":
            return { session_id: "kube-session-7", subscription_id: "kube-watch-1" };
          case "acknowledge_kubernetes_pod_watch":
            return true;
          case "stop_kubernetes_pod_watch":
            finish?.("stopped");
            return true;
          default:
            return null;
        }
      });
      const state = new KubernetesWorkloadsState({
        invoke,
        invokeChannel: async (_command, _args, onMessage) => {
          handler = onMessage;
          return await new Promise((resolve) => {
            finish = resolve;
          });
        },
      });
      await state.loadCredentials();
      await state.openSession();
      state.namespace = "workloads";
      state.listPods();
      const query = state.queryOptions();
      if (query.enabled) await query.queryFn({ queryKey: query.queryKey });
      const stream = state.startWatch();
      await vi.waitFor(() => expect(handler).toBeTypeOf("function"));
      const send = async (event: Record<string, unknown>): Promise<void> => {
        if (handler === undefined) throw new Error("watch channel did not open");
        handler(event);
        await vi.waitFor(() =>
          expect(invoke).toHaveBeenCalledWith(
            "acknowledge_kubernetes_pod_watch",
            expect.objectContaining({ sequence: event.sequence }),
          ),
        );
      };
      await send(watchEvent("1", "1", "snapshot_begin"));
      await send(watchEvent("1", "2", "snapshot_batch", [pod("api", "uid-old", "rv-1")]));
      await send(watchEvent("1", "3", "snapshot_complete"));
      expect(state.watchStatus).toBe("live");
      invoke.mockClear();
      state[field] = "draft-value";
      await send(watchEvent("1", "4", "upsert", [], pod("api", "uid-new", "rv-2")));
      expect(state.watchStatus).toBe("live");
      expect(state.watchPods).toContainEqual(pod("api", "uid-new", "rv-2"));
      expect(invoke).not.toHaveBeenCalledWith("stop_kubernetes_pod_watch", expect.anything());
      expect(invoke).not.toHaveBeenCalledWith("open_kubernetes_pod_watch", expect.anything());
      expect(invoke).not.toHaveBeenCalledWith("list_kubernetes_pods", expect.anything());
      await state.stopWatch();
      await stream;
      await state.closeSession();
    },
  );

  it("ignores a failed watch acquisition after a replacement query is applied", async () => {
    let rejectOld: ((reason: unknown) => void) | undefined;
    const invoke = vi.fn<IpcTransport["invoke"]>(async (command, args) => {
      switch (command) {
        case "list_kubernetes_credentials":
          return [
            {
              credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
              context_label: "synthetic",
              storage_mode: "session_only",
            },
          ];
        case "open_kubernetes_session":
          return {
            session_id: "kube-session-7",
            context_label: "synthetic",
            storage_mode: "session_only",
          };
        case "list_kubernetes_pods":
          return { ...snapshot, namespace: args?.["namespace"], items: [] };
        case "open_kubernetes_pod_watch":
          return await new Promise((_resolve, reject) => {
            rejectOld = reject;
          });
        default:
          return true;
      }
    });
    const state = new KubernetesWorkloadsState({ invoke });
    await state.loadCredentials();
    await state.openSession();
    state.namespace = "workloads";
    state.listPods();
    const query = state.queryOptions();
    if (query.enabled) await query.queryFn({ queryKey: query.queryKey });
    const oldWatch = state.startWatch();
    await vi.waitFor(() => expect(rejectOld).toBeTypeOf("function"));
    state.namespace = "replacement";
    state.listPods();
    rejectOld?.({
      code: "KUBERNETES_TRANSPORT",
      action: "open_kubernetes_pod_watch",
      target: null,
      retryable: false,
      message: "Synthetic transport failure.",
    });
    await oldWatch;
    expect(state.watchStatus).toBe("stopped");
    expect(state.watchError).toBeNull();
    await state.closeSession();
  });

  it("releases a late acquired watch after applying a replacement query", async () => {
    let resolveOpen: ((value: unknown) => void) | undefined;
    let finishStream: ((value: unknown) => void) | undefined;
    const invoke = vi.fn<IpcTransport["invoke"]>(async (command, args) => {
      switch (command) {
        case "list_kubernetes_credentials":
          return [
            {
              credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
              context_label: "synthetic",
              storage_mode: "session_only",
            },
          ];
        case "open_kubernetes_session":
          return {
            session_id: "kube-session-7",
            context_label: "synthetic",
            storage_mode: "session_only",
          };
        case "list_kubernetes_pods":
          return { ...snapshot, namespace: args?.["namespace"], items: [] };
        case "open_kubernetes_pod_watch":
          return await new Promise((resolve) => {
            resolveOpen = resolve;
          });
        case "stop_kubernetes_pod_watch":
          finishStream?.("stopped");
          return true;
        default:
          return true;
      }
    });
    const state = new KubernetesWorkloadsState({
      invoke,
      invokeChannel: async () =>
        await new Promise((resolve) => {
          finishStream = resolve;
        }),
    });
    await state.loadCredentials();
    await state.openSession();
    state.namespace = "workloads";
    state.listPods();
    const query = state.queryOptions();
    if (query.enabled) await query.queryFn({ queryKey: query.queryKey });
    const oldWatch = state.startWatch();
    await vi.waitFor(() => expect(resolveOpen).toBeTypeOf("function"));
    state.namespace = "replacement";
    state.listPods();
    resolveOpen?.({ session_id: "kube-session-7", subscription_id: "kube-watch-1" });
    await oldWatch;
    expect(
      invoke.mock.calls.filter(([command]) => command === "stop_kubernetes_pod_watch"),
    ).toHaveLength(1);
    expect(state.watchStatus).toBe("stopped");
    expect(state.watchError).toBeNull();
    await state.closeSession();
  });

  it("keeps the prior generation stale until an atomic relist completes and applies UID changes", async () => {
    let onMessage: ((message: unknown) => void) | undefined;
    let finishStream: ((value: unknown) => void) | undefined;
    const invoke = vi.fn<IpcTransport["invoke"]>(async (command) => {
      switch (command) {
        case "list_kubernetes_credentials":
          return [
            {
              credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
              context_label: "synthetic",
              storage_mode: "session_only",
            },
          ];
        case "open_kubernetes_session":
          return {
            session_id: "kube-session-7",
            context_label: "synthetic",
            storage_mode: "session_only",
          };
        case "list_kubernetes_pods":
          return { ...snapshot, items: [pod("api", "uid-old", "rv-1")] };
        case "open_kubernetes_pod_watch":
          return {
            session_id: "kube-session-7",
            subscription_id: "kube-watch-1",
          };
        case "acknowledge_kubernetes_pod_watch":
          return true;
        case "stop_kubernetes_pod_watch":
          finishStream?.("stopped");
          return true;
        default:
          return null;
      }
    });
    const transport: IpcTransport = {
      invoke,
      invokeChannel: async (_command, _args, handler) => {
        onMessage = handler;
        return await new Promise((resolve) => {
          finishStream = resolve;
        });
      },
    };
    const state = new KubernetesWorkloadsState(transport);
    await state.loadCredentials();
    await state.openSession();
    state.namespace = "workloads";
    state.listPods();
    const query = state.queryOptions();
    if (query.enabled) {
      await query.queryFn({ queryKey: query.queryKey });
    }

    const stream = state.startWatch();
    await vi.waitFor(() => expect(onMessage).toBeTypeOf("function"));
    const send = async (event: Record<string, unknown>): Promise<void> => {
      const handler = onMessage;
      if (handler === undefined) {
        throw new Error("the watch channel has not opened");
      }
      handler(event);
      await vi.waitFor(() => {
        expect(invoke).toHaveBeenCalledWith(
          "acknowledge_kubernetes_pod_watch",
          expect.objectContaining({ sequence: event.sequence }),
        );
      });
      await Promise.resolve();
    };

    await send(watchEvent("1", "1", "snapshot_begin"));
    expect(state.watchStatus).toBe("stale");
    expect(state.watchPods.map((item) => item.uid)).toEqual(["uid-old"]);
    await send(watchEvent("1", "2", "snapshot_batch", [pod("api", "uid-old", "rv-1")]));
    await send(watchEvent("1", "3", "snapshot_complete"));
    expect(state.watchStatus).toBe("live");

    await send(watchEvent("1", "4", "delete", [], null, "uid-old", "api"));
    await send(watchEvent("1", "5", "upsert", [], pod("api", "uid-new", "rv-3")));
    expect(state.watchPods).toEqual([pod("api", "uid-new", "rv-3")]);

    await send(watchEvent("2", "6", "snapshot_begin"));
    expect(state.watchStatus).toBe("stale");
    expect(state.watchPods).toEqual([pod("api", "uid-new", "rv-3")]);
    await send(watchEvent("2", "7", "snapshot_batch", [pod("api", "uid-new", "rv-3")]));
    await send(watchEvent("2", "8", "snapshot_complete"));
    expect(state.watchStatus).toBe("live");
    expect(state.watchPods).toEqual([pod("api", "uid-new", "rv-3")]);

    await state.stopWatch();
    await stream;
    expect(state.watchStatus).toBe("stopped");
    await state.closeSession();
  });

  it("rejects sequence gaps and asks the backend to stop the foreign stream", async () => {
    const invoke = vi.fn<IpcTransport["invoke"]>(async (command) => {
      if (command === "list_kubernetes_credentials") {
        return [
          {
            credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
            context_label: "synthetic",
            storage_mode: "session_only",
          },
        ];
      }
      if (command === "open_kubernetes_session") {
        return {
          session_id: "kube-session-7",
          context_label: "synthetic",
          storage_mode: "session_only",
        };
      }
      if (command === "open_kubernetes_pod_watch") {
        return { session_id: "kube-session-7", subscription_id: "kube-watch-2" };
      }
      if (command === "stop_kubernetes_pod_watch") {
        return true;
      }
      return null;
    });
    const transport: IpcTransport = {
      invoke,
      invokeChannel: async (_command, _args, handler) => {
        handler(watchEvent("1", "2", "snapshot_begin", [], null, null, null, "kube-watch-2"));
        return "stopped";
      },
    };
    const state = new KubernetesWorkloadsState(transport);
    await state.loadCredentials();
    await state.openSession();
    state.namespace = "workloads";
    state.listPods();
    await state.startWatch();
    expect(state.watchStatus).toBe("failed");
    expect(invoke).toHaveBeenCalledWith(
      "stop_kubernetes_pod_watch",
      expect.objectContaining({ subscriptionId: "kube-watch-2" }),
    );
    await state.closeSession();
  });

  it("stops the old namespace subscription and ignores its later events", async () => {
    let nextSubscription = 0;
    const handlers = new Map<string, (message: unknown) => void>();
    const finishStreams = new Map<string, (end: string) => void>();
    const invoke = vi.fn<IpcTransport["invoke"]>(async (command, args) => {
      switch (command) {
        case "list_kubernetes_credentials":
          return [
            {
              credential_handle: "kubecred-AAAAAAAAAAAAAAAAAAAAAA",
              context_label: "synthetic",
              storage_mode: "session_only",
            },
          ];
        case "open_kubernetes_session":
          return {
            session_id: "kube-session-7",
            context_label: "synthetic",
            storage_mode: "session_only",
          };
        case "list_kubernetes_pods": {
          const namespace = args?.["namespace"];
          if (typeof namespace !== "string") throw new Error("expected a namespace");
          return {
            ...snapshot,
            namespace,
            items: [pod("api", `uid-${namespace}`, "rv-1", namespace)],
          };
        }
        case "open_kubernetes_pod_watch":
          nextSubscription += 1;
          return {
            session_id: "kube-session-7",
            subscription_id: `kube-watch-${nextSubscription}`,
          };
        case "stop_kubernetes_pod_watch": {
          const subscriptionId = args?.["subscriptionId"];
          if (typeof subscriptionId === "string") finishStreams.get(subscriptionId)?.("stopped");
          return true;
        }
        case "acknowledge_kubernetes_pod_watch":
          return true;
        default:
          return null;
      }
    });
    const transport: IpcTransport = {
      invoke,
      invokeChannel: async (_command, args, handler) => {
        const subscriptionId = args["subscriptionId"];
        if (typeof subscriptionId !== "string") throw new Error("expected a subscription");
        handlers.set(subscriptionId, handler);
        return await new Promise((resolve) => {
          finishStreams.set(subscriptionId, (end) => resolve(end));
        });
      },
    };
    const state = new KubernetesWorkloadsState(transport);
    await state.loadCredentials();
    await state.openSession();
    state.namespace = "workloads";
    state.listPods();
    let query = state.queryOptions();
    if (query.enabled) await query.queryFn({ queryKey: query.queryKey });

    const oldStream = state.startWatch();
    await vi.waitFor(() => expect(handlers.has("kube-watch-1")).toBe(true));
    const oldHandler = handlers.get("kube-watch-1");
    if (oldHandler === undefined) throw new Error("the original watch channel did not open");

    state.namespace = "other-workloads";
    state.listPods();
    await oldStream;
    expect(invoke).toHaveBeenCalledWith(
      "stop_kubernetes_pod_watch",
      expect.objectContaining({ subscriptionId: "kube-watch-1" }),
    );
    query = state.queryOptions();
    if (query.enabled) await query.queryFn({ queryKey: query.queryKey });

    const newStream = state.startWatch();
    await vi.waitFor(() => expect(handlers.has("kube-watch-2")).toBe(true));
    oldHandler(watchEvent("1", "1", "upsert", [], pod("api", "uid-old", "rv-old")));
    expect(state.watchPods).toEqual([pod("api", "uid-other-workloads", "rv-1", "other-workloads")]);

    const newHandler = handlers.get("kube-watch-2");
    if (newHandler === undefined) throw new Error("the replacement watch channel did not open");
    newHandler(watchEvent("1", "1", "snapshot_begin", [], null, null, null, "kube-watch-2"));
    expect(state.watchStatus).toBe("stale");
    newHandler(
      watchEvent(
        "1",
        "2",
        "snapshot_batch",
        [pod("api", "uid-other-workloads", "rv-2", "other-workloads")],
        null,
        null,
        null,
        "kube-watch-2",
      ),
    );
    expect(state.watchStatus).toBe("stale");
    newHandler(watchEvent("1", "3", "snapshot_complete", [], null, null, null, "kube-watch-2"));
    await vi.waitFor(() =>
      expect(invoke).toHaveBeenCalledWith(
        "acknowledge_kubernetes_pod_watch",
        expect.objectContaining({ subscriptionId: "kube-watch-2", sequence: "3" }),
      ),
    );
    expect(state.watchStatus).toBe("live");
    expect(state.watchPods).toEqual([pod("api", "uid-other-workloads", "rv-2", "other-workloads")]);

    await state.stopWatch();
    await newStream;
    await state.closeSession();
  });
});

const snapshot = {
  session_id: "kube-session-7",
  namespace: "workloads",
  resource_version: "rv-1",
  complete: true,
  items: [] as ReturnType<typeof pod>[],
};

function pod(name: string, uid: string, resourceVersion: string, namespace = "workloads") {
  return {
    name,
    namespace,
    uid,
    resource_version: resourceVersion,
    phase: "Running",
    readiness: "ready" as const,
  };
}

function watchEvent(
  generation: string,
  sequence: string,
  change: string,
  items: ReturnType<typeof pod>[] = [],
  currentPod: ReturnType<typeof pod> | null = null,
  uid: string | null = null,
  name: string | null = null,
  subscriptionId = "kube-watch-1",
): Record<string, unknown> {
  return {
    session_id: "kube-session-7",
    subscription_id: subscriptionId,
    generation,
    sequence,
    change,
    items,
    pod: currentPod,
    uid,
    name,
  };
}
