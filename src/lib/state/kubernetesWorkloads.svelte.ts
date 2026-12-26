import type { KubernetesCredentialSummaryDto } from "../ipc/generated/KubernetesCredentialSummaryDto";
import type { KubernetesPodDto } from "../ipc/generated/KubernetesPodDto";
import type { KubernetesPodListDto } from "../ipc/generated/KubernetesPodListDto";
import type { KubernetesSessionDto } from "../ipc/generated/KubernetesSessionDto";
import type { IpcTransport } from "../ipc/transport";
import type {
  KubernetesPodWatchConsumerEvent,
  KubernetesPodWatchLease,
} from "../ipc/kubernetesPodWatchRegistry";
import {
  closeKubernetesSession,
  IpcApplicationError,
  IpcTransportError,
  listKubernetesCredentials,
  listKubernetesPods,
  openKubernetesSession,
} from "../ipc/transport";
import { acquireKubernetesPodWatch } from "../ipc/kubernetesPodWatchRegistry";
import { IpcContractError } from "../ipc/validation";

/** Cache identity for one whole backend-collected Pod snapshot. */
export type KubernetesPodQueryKey = readonly [
  "kubernetes",
  "pods",
  string,
  string,
  "pods",
  string | null,
  string | null,
  "complete-snapshot",
  number,
];

const DISABLED_QUERY_KEY: KubernetesPodQueryKey = [
  "kubernetes",
  "pods",
  "",
  "",
  "pods",
  null,
  null,
  "complete-snapshot",
  0,
];

/**
 * Shell-owned state for the Kubernetes workload view.
 *
 * It owns one backend session and only safe credential/session projections.
 * Pod snapshots stay in TanStack Query's cache. Every snapshot key includes
 * the session, namespace, resource, selectors, and the backend's complete-
 * snapshot page identity, so a late response for an earlier query cannot be
 * displayed for a replacement context. Disposing the shell closes its session.
 */
export class KubernetesWorkloadsState {
  /** Credentials loaded only after the user asks to show saved contexts. */
  credentials = $state.raw<readonly KubernetesCredentialSummaryDto[]>([]);
  /** Opaque handle selected for the next session. */
  selectedHandle = $state("");
  /** Current backend session, or `null` when none is open. */
  session = $state.raw<KubernetesSessionDto | null>(null);
  /** Namespace used for the next explicit list request. */
  namespace = $state("default");
  /** Optional Kubernetes label selector. */
  labelSelector = $state("");
  /** Optional Kubernetes field selector. */
  fieldSelector = $state("");
  /** Safe message for credential listing or session actions. */
  actionError = $state<string | null>(null);
  /** True while a credential or session command is running. */
  busy = $state(false);
  /** Whether a Pod list has been requested for the current input identity. */
  hasRequestedPods = $state(false);
  /** Latest UID-keyed live projection. Old rows stay visible while stale. */
  watchPods = $state.raw<readonly KubernetesPodDto[]>([]);
  /** Current watch lifecycle for visible stale/reconnect feedback. */
  watchStatus = $state<"stopped" | "connecting" | "live" | "stale" | "failed">("stopped");
  /** Safe explanation for the last watch termination. */
  watchError = $state<string | null>(null);

  #queryKey = $state.raw<KubernetesPodQueryKey | null>(null);
  #pendingList: KubernetesPodQueryKey | null = null;
  #requestGeneration = 0;
  #watchIdentity: { sessionId: string; subscriptionId: string } | null = null;
  #watchLease: KubernetesPodWatchLease | null = null;
  #watchQuery: KubernetesPodQueryKey | null = null;
  #watchSequence = 0n;
  #watchGeneration = 0n;
  #watchRequest = 0;
  #staging: Map<string, KubernetesPodDto> | null = null;
  #live = new Map<string, KubernetesPodDto>();
  readonly #transport: IpcTransport | undefined;

  /** @param transport Native command boundary; `undefined` in an ordinary browser. */
  constructor(transport: IpcTransport | undefined) {
    this.#transport = transport;
  }

  /** True when native commands are available. */
  get native(): boolean {
    return this.#transport !== undefined;
  }

  /**
   * Applied complete-snapshot query identity, or `null` before a list request
   * for the open session. Editing the draft fields never changes it; only
   * {@link listPods} creates a new applied key.
   */
  get queryKey(): KubernetesPodQueryKey | null {
    const applied = this.#queryKey;
    const session = this.session;
    return applied !== null && session !== null && applied[2] === session.session_id
      ? applied
      : null;
  }

  /** Namespace of the applied snapshot, or `null` before a list is applied. */
  get appliedNamespace(): string | null {
    return this.queryKey?.[3] ?? null;
  }

  /** Explains a list failure using only the applied target and a safe cause. */
  podListError(cause: unknown): string {
    const context = this.session?.context_label ?? "this context";
    const namespace = this.appliedNamespace;
    const target = namespace === null ? context : `${context} in namespace ${namespace}`;
    const failure = kubernetesFailure(cause);
    return `Could not list Pods for ${target}. ${failure.reason} ${failure.nextStep ?? "Try listing Pods again."}`;
  }

  /** Returns reactive TanStack options for the current query identity. */
  queryOptions() {
    const currentKey = this.queryKey;
    const queryKey = currentKey ?? DISABLED_QUERY_KEY;
    return {
      queryKey,
      enabled: currentKey !== null,
      queryFn: ({ queryKey: requestedKey }: { queryKey: KubernetesPodQueryKey }) =>
        this.#readSnapshot(requestedKey),
      retry: false,
      retryOnMount: false,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      staleTime: Infinity,
      gcTime: 0,
    };
  }

  /** Loads saved credential labels after the user explicitly requests them. */
  async loadCredentials(): Promise<void> {
    const transport = this.#transport;
    if (transport === undefined || this.busy) {
      return;
    }
    this.busy = true;
    this.actionError = null;
    try {
      this.credentials = await listKubernetesCredentials(transport);
      if (
        !this.credentials.some((credential) => credential.credential_handle === this.selectedHandle)
      ) {
        this.selectedHandle = this.credentials[0]?.credential_handle ?? "";
      }
    } catch (cause: unknown) {
      const failure = kubernetesFailure(cause);
      this.actionError = `Could not load saved Kubernetes contexts. ${failure.reason} ${failure.nextStep ?? "Try loading saved contexts again."}`;
    } finally {
      this.busy = false;
    }
  }

  /** Selects only a handle present in the latest validated credential listing. */
  selectCredential(handle: string): void {
    if (this.credentials.some((credential) => credential.credential_handle === handle)) {
      this.selectedHandle = handle;
    }
  }

  /** Opens the selected credential, closing the prior session before replacement. */
  async openSession(): Promise<void> {
    const transport = this.#transport;
    const selected = this.credentials.find(
      ({ credential_handle }) => credential_handle === this.selectedHandle,
    );
    if (transport === undefined || selected === undefined || this.busy) {
      return;
    }

    this.busy = true;
    this.actionError = null;
    this.#queryKey = null;
    this.#pendingList = null;
    this.hasRequestedPods = false;
    this.#live.clear();
    this.watchPods = [];
    await this.stopWatch();
    this.watchStatus = "stopped";
    this.watchError = null;
    const previous = this.session;
    try {
      if (previous !== null) {
        await closeKubernetesSession(transport, previous.session_id);
        this.session = null;
      }
      const session = await openKubernetesSession(transport, selected.credential_handle);
      this.session = session;
      this.#live.clear();
      this.watchPods = [];
    } catch (cause: unknown) {
      this.actionError =
        this.session === previous && previous !== null
          ? sessionError("close", previous.context_label, cause)
          : sessionError("open", selected.context_label, cause);
    } finally {
      this.busy = false;
    }
  }

  /**
   * Restores the draft fields from the applied query, or the documented initial
   * values before one is applied. It never issues a request.
   */
  restoreDraft(): void {
    const applied = this.queryKey;
    this.namespace = applied?.[3] ?? "default";
    this.labelSelector = applied?.[5] ?? "";
    this.fieldSelector = applied?.[6] ?? "";
  }

  /** Starts a Pod snapshot request using the current session and query fields. */
  listPods(): void {
    if (this.#transport === undefined || this.session === null || this.busy) {
      return;
    }
    const pending = this.#pendingList;
    if (
      pending !== null &&
      this.#sameQueryKey(pending, this.#makeQueryKey(this.session.session_id, pending[8]))
    ) {
      return;
    }
    this.#requestGeneration =
      this.#requestGeneration === Number.MAX_SAFE_INTEGER ? 1 : this.#requestGeneration + 1;
    const query = this.#makeQueryKey(this.session.session_id, this.#requestGeneration);
    this.#pendingList = query;
    const retired = this.#detachWatch();
    this.#queryKey = query;
    this.hasRequestedPods = true;
    this.#live.clear();
    this.watchPods = [];
    // The retired watch's cleanup still belongs to the old registry entry.
    void this.#releaseWatch(retired, null).catch(() => undefined);
    this.watchStatus = "stopped";
    this.watchError = null;
  }

  /** Opens an acknowledged live watch for the currently requested Pod query. */
  async startWatch(): Promise<void> {
    const transport = this.#transport;
    const session = this.session;
    const queryKey = this.queryKey;
    if (transport === undefined || session === null || queryKey === null) {
      return;
    }
    // The token is taken before any await, so a later apply or stop always
    // supersedes this start, even while the previous lease is still releasing.
    const previous = this.#detachWatch();
    const request = this.#watchRequest;
    this.watchError = null;
    this.watchStatus = this.#live.size > 0 ? "stale" : "connecting";
    const target = watchTarget(session.context_label, queryKey[3]);
    await this.#releaseWatch(previous, { request, target });
    const ownsRequest = (): boolean =>
      request === this.#watchRequest && this.#isAppliedQuery(queryKey);
    if (!ownsRequest()) {
      return;
    }
    const [, , sessionId, namespace, , labelSelector, fieldSelector] = queryKey;
    try {
      const lease = await acquireKubernetesPodWatch(
        transport,
        { sessionId, namespace, labelSelector, fieldSelector },
        (event) => {
          if (request === this.#watchRequest) this.#applyWatchEvent(event);
        },
        ownsRequest,
      );
      if (
        request !== this.#watchRequest ||
        !this.#isAppliedQuery(queryKey) ||
        lease.identity.session_id !== sessionId
      ) {
        await this.#releaseWatch(lease, null);
        return;
      }
      this.#watchIdentity = {
        sessionId: lease.identity.session_id,
        subscriptionId: lease.identity.subscription_id,
      };
      this.#watchLease = lease;
      this.watchError = null;
      this.#watchQuery = queryKey;
      this.#watchSequence = 0n;
      this.#watchGeneration = 0n;
      this.#staging = null;
      lease.activate();
      const end = await lease.done;
      if (this.#watchLease !== lease) {
        return;
      }
      this.#watchIdentity = null;
      this.#watchLease = null;
      this.#watchQuery = null;
      this.#staging = null;
      if (end === "stopped") {
        this.watchStatus = "stopped";
      } else if (end === "stale" || end === "queue_overflow" || end === "acknowledgement_timeout") {
        this.watchStatus = "stale";
        this.watchError = `${target}. ${watchEndMessage(end)}`;
      } else if (end === "channel_closed") {
        this.watchStatus = "stale";
        this.watchError = `${target}. The live watch channel closed. Reconnect to refresh this projection.`;
      } else {
        this.watchStatus = "failed";
        this.watchError = `${target}. The Kubernetes API could not continue this watch. Reconnect to try again.`;
      }
    } catch (cause: unknown) {
      // A superseded acquisition owns no state; its replacement or stop already
      // reset the projection, so its failure must not reach the new view.
      if (request !== this.#watchRequest) {
        return;
      }
      this.#watchIdentity = null;
      this.#watchLease = null;
      this.#watchQuery = null;
      this.#staging = null;
      this.watchStatus = cause instanceof IpcContractError ? "failed" : "stale";
      const failure = kubernetesFailure(cause);
      this.watchError = `Could not start the ${target}. ${failure.reason} ${failure.nextStep ?? "Reconnect to try again."}`;
    }
  }

  /** Stops this view's watch while retaining its session and last projection. */
  async stopWatch(): Promise<void> {
    const query = this.queryKey;
    const context = this.session?.context_label;
    const lease = this.#detachWatch();
    const request = this.#watchRequest;
    if (this.watchStatus !== "stale" && this.watchStatus !== "failed") {
      this.watchStatus = "stopped";
    }
    await this.#releaseWatch(
      lease,
      query === null || context === undefined
        ? null
        : {
            request,
            target: watchTarget(context, query[3]),
          },
    );
  }

  /**
   * Supersedes the current watch. It advances the request token and detaches
   * the identity synchronously, so no late acquisition, event or stop can
   * publish into a successor. The caller must release the returned lease.
   */
  #detachWatch(): KubernetesPodWatchLease | null {
    const lease = this.#watchLease;
    this.#watchRequest += 1;
    this.#watchIdentity = null;
    this.#watchLease = null;
    this.#watchQuery = null;
    this.#staging = null;
    return lease;
  }

  /** Releases a detached lease. A failure is shown only while its request is still current. */
  async #releaseWatch(
    lease: KubernetesPodWatchLease | null,
    owner: { readonly request: number; readonly target: string } | null,
  ): Promise<void> {
    if (lease === null) {
      return;
    }
    try {
      await lease.release();
    } catch (cause: unknown) {
      if (owner?.request === this.#watchRequest) {
        this.watchStatus = "failed";
        this.watchError = `Could not stop the ${owner.target}. ${kubernetesFailure(cause).reason} Close the Kubernetes session to cancel its watches.`;
      }
    }
  }

  /** Closes the current backend session and hides its snapshot identity. */
  async closeSession(): Promise<void> {
    const transport = this.#transport;
    const session = this.session;
    if (transport === undefined || session === null || this.busy) {
      return;
    }
    this.busy = true;
    this.actionError = null;
    this.#queryKey = null;
    this.#pendingList = null;
    this.hasRequestedPods = false;
    this.#live.clear();
    this.watchPods = [];
    await this.stopWatch();
    this.watchStatus = "stopped";
    this.watchError = null;
    try {
      await closeKubernetesSession(transport, session.session_id);
      this.session = null;
    } catch (cause: unknown) {
      this.actionError = sessionError("close", session.context_label, cause);
    } finally {
      this.busy = false;
    }
  }

  /** Closes the shell-owned Kubernetes session when the application shell unmounts. */
  dispose(): void {
    const transport = this.#transport;
    const session = this.session;
    const lease = this.#detachWatch();
    const stop = lease?.release().catch(() => undefined) ?? Promise.resolve();
    if (transport !== undefined && session !== null) {
      void stop
        .then(() => closeKubernetesSession(transport, session.session_id))
        .catch(() => undefined);
    }
  }

  async #readSnapshot(queryKey: KubernetesPodQueryKey): Promise<KubernetesPodListDto> {
    const transport = this.#transport;
    const [
      ,
      ,
      sessionId,
      namespace,
      resource,
      labelSelector,
      fieldSelector,
      pageIdentity,
      generation,
    ] = queryKey;
    if (
      transport === undefined ||
      sessionId === "" ||
      resource !== "pods" ||
      pageIdentity !== "complete-snapshot" ||
      !Number.isSafeInteger(generation) ||
      generation < 1
    ) {
      throw new IpcContractError();
    }
    try {
      const result = await listKubernetesPods(
        transport,
        sessionId,
        namespace,
        labelSelector,
        fieldSelector,
      );
      if (result.session_id !== sessionId || result.namespace !== namespace) {
        throw new IpcContractError();
      }
      if (this.#isAppliedQuery(queryKey)) {
        this.#live = new Map(result.items.map((pod) => [pod.uid, pod]));
        this.watchPods = result.items;
      }
      return result;
    } finally {
      if (this.#pendingList !== null && this.#sameQueryKey(this.#pendingList, queryKey)) {
        this.#pendingList = null;
      }
    }
  }

  #isAppliedQuery(queryKey: KubernetesPodQueryKey): boolean {
    const current = this.queryKey;
    return current !== null && this.#sameQueryKey(current, queryKey);
  }

  #sameQueryKey(left: KubernetesPodQueryKey, right: KubernetesPodQueryKey): boolean {
    return left.every((part, index) => part === right[index]);
  }

  #applyWatchEvent(event: KubernetesPodWatchConsumerEvent): void {
    const identity = this.#watchIdentity;
    const queryKey = this.#watchQuery;
    if (
      identity === null ||
      queryKey === null ||
      event.session_id !== identity.sessionId ||
      event.subscription_id !== identity.subscriptionId ||
      !this.#isAppliedQuery(queryKey)
    ) {
      throw new IpcContractError();
    }
    const sequence = BigInt(event.sequence);
    const generation = BigInt(event.generation);
    if (sequence !== this.#watchSequence + 1n) {
      throw new IpcContractError();
    }
    this.#watchSequence = sequence;
    switch (event.change) {
      case "snapshot_begin":
        if (generation !== this.#watchGeneration + 1n) {
          throw new IpcContractError();
        }
        this.#watchGeneration = generation;
        this.#staging = new Map();
        this.watchStatus = "stale";
        return;
      case "snapshot_batch": {
        const staging = this.#staging;
        if (generation !== this.#watchGeneration || staging === null) {
          throw new IpcContractError();
        }
        for (const pod of event.items) {
          if (pod.namespace !== queryKey[3] || staging.has(pod.uid)) {
            throw new IpcContractError();
          }
          staging.set(pod.uid, pod);
        }
        return;
      }
      case "snapshot_complete":
        if (generation !== this.#watchGeneration || this.#staging === null) {
          throw new IpcContractError();
        }
        this.#live = this.#staging;
        this.#staging = null;
        this.watchPods = [...this.#live.values()].sort((left, right) =>
          left.name.localeCompare(right.name),
        );
        this.watchStatus = "live";
        return;
      case "upsert": {
        const pod = event.pod;
        if (
          generation !== this.#watchGeneration ||
          this.#staging !== null ||
          pod === null ||
          pod.namespace !== queryKey[3]
        ) {
          throw new IpcContractError();
        }
        const previous = this.#live.get(pod.uid);
        if (previous !== undefined && previous.resource_version === pod.resource_version) {
          if (!samePodProjection(previous, pod)) {
            throw new IpcContractError();
          }
          return;
        }
        this.#live.set(pod.uid, pod);
        this.watchPods = [...this.#live.values()].sort((left, right) =>
          left.name.localeCompare(right.name),
        );
        return;
      }
      case "delete":
        if (generation !== this.#watchGeneration || this.#staging !== null) {
          throw new IpcContractError();
        }
        this.#live.delete(event.uid ?? "");
        this.watchPods = [...this.#live.values()].sort((left, right) =>
          left.name.localeCompare(right.name),
        );
        return;
      case "stale":
        if (generation !== this.#watchGeneration) {
          throw new IpcContractError();
        }
        this.watchStatus = "stale";
        return;
      default: {
        const exhaustive: never = event.change;
        throw exhaustive;
      }
    }
  }

  #makeQueryKey(sessionId: string, generation: number): KubernetesPodQueryKey {
    return [
      "kubernetes",
      "pods",
      sessionId,
      this.namespace.trim(),
      "pods",
      optionalSelector(this.labelSelector),
      optionalSelector(this.fieldSelector),
      "complete-snapshot",
      generation,
    ];
  }
}

interface KubernetesFailure {
  readonly reason: string;
  readonly nextStep?: string;
}

const KUBERNETES_FAILURES: ReadonlyMap<string, KubernetesFailure> = new Map([
  [
    "KUBERNETES_UNAUTHORIZED",
    {
      reason: "The Kubernetes API rejected the credential.",
      nextStep: "Import a current kubeconfig in Settings, then open the context again.",
    },
  ],
  [
    "KUBERNETES_FORBIDDEN",
    {
      reason: "The Kubernetes API denied access for this credential.",
      nextStep: "Choose another namespace, or open a context whose credential can read Pods here.",
    },
  ],
  [
    "KUBERNETES_API_UNSUPPORTED",
    {
      reason: "This Kubernetes API server does not provide the Pod API.",
      nextStep: "Choose a context that supports the Pod API.",
    },
  ],
  [
    "KUBERNETES_NAMESPACE_NOT_FOUND",
    {
      reason: "The namespace was not found.",
      nextStep: "Choose an existing namespace, then list again.",
    },
  ],
  [
    "KUBERNETES_QUERY_INVALID",
    {
      reason: "Kubernetes rejected the query.",
      nextStep: "Correct the namespace or selector, then submit it again.",
    },
  ],
  [
    "KUBERNETES_CONTINUATION_EXPIRED",
    {
      reason: "The snapshot expired.",
      nextStep: "List again to take a new snapshot.",
    },
  ],
  [
    "KUBERNETES_CERTIFICATE_INVALID",
    {
      reason: "The Kubernetes API certificate could not be verified.",
      nextStep: "Check the kubeconfig and the server certificate before trying again.",
    },
  ],
  [
    "KUBERNETES_UNAVAILABLE",
    {
      reason: "The Kubernetes API is unavailable.",
      nextStep: "Check the connection and try again.",
    },
  ],
  ["KUBERNETES_CAPACITY_EXCEEDED", { reason: "The Kubernetes request limit was reached." }],
  ["KUBERNETES_RESPONSE_INVALID", { reason: "The Kubernetes API returned an invalid response." }],
  [
    "KUBERNETES_CREDENTIAL_UNKNOWN",
    {
      reason: "The saved credential is no longer available.",
      nextStep: "Load saved contexts again or reimport the kubeconfig in Settings.",
    },
  ],
  [
    "KUBERNETES_CREDENTIAL_INVALID",
    {
      reason: "The saved credential is not a supported kubeconfig.",
      nextStep: "Import a valid kubeconfig in Settings.",
    },
  ],
  [
    "KUBERNETES_SESSION_UNKNOWN",
    {
      reason: "The Kubernetes session is no longer open.",
      nextStep: "Open the context again.",
    },
  ],
  [
    "KUBERNETES_SESSION_UNAVAILABLE",
    {
      reason: "Kubernetes session state is unavailable.",
      nextStep: "Restart the application and try again.",
    },
  ],
  [
    "KUBERNETES_SESSION_LIMIT",
    {
      reason: "The Kubernetes session limit was reached.",
      nextStep: "Close a session before opening another.",
    },
  ],
  [
    "KUBERNETES_CLIENT_UNAVAILABLE",
    {
      reason: "The Kubernetes client could not be created for this credential.",
      nextStep: "Check the kubeconfig or select another saved context.",
    },
  ],
  ["KUBERNETES_WATCH_UNKNOWN", { reason: "The Kubernetes watch is no longer active." }],
]);

function kubernetesFailure(cause: unknown): KubernetesFailure {
  if (cause instanceof IpcApplicationError) {
    return (
      KUBERNETES_FAILURES.get(cause.detail.code) ?? {
        reason: "The native application reported a Kubernetes error.",
      }
    );
  }
  if (cause instanceof IpcContractError) {
    return { reason: "The native application returned invalid Kubernetes data." };
  }
  if (cause instanceof IpcTransportError) {
    return { reason: "The connection to the native application failed." };
  }
  return { reason: "The native application could not complete the request." };
}

function sessionError(action: "open" | "close", context: string, cause: unknown): string {
  const failure = kubernetesFailure(cause);
  return `Could not ${action} the Kubernetes session for ${context}. ${failure.reason} ${failure.nextStep ?? `Try to ${action} the session again.`}`;
}

function watchTarget(context: string, namespace: string): string {
  return `Pod watch for ${context} in namespace ${namespace}`;
}

function optionalSelector(value: string): string | null {
  const trimmed = value.trim();
  return trimmed === "" ? null : trimmed;
}

function samePodProjection(left: KubernetesPodDto, right: KubernetesPodDto): boolean {
  return (
    left.name === right.name &&
    left.namespace === right.namespace &&
    left.uid === right.uid &&
    left.resource_version === right.resource_version &&
    left.phase === right.phase &&
    left.readiness === right.readiness
  );
}

function watchEndMessage(end: "stale" | "queue_overflow" | "acknowledgement_timeout"): string {
  switch (end) {
    case "stale":
      return "The API watch could not rebuild a complete Pod snapshot. Reconnect to refresh it.";
    case "queue_overflow":
      return "The live watch exceeded its delivery bound. Reconnect to refresh this projection.";
    case "acknowledgement_timeout":
      return "The live view did not acknowledge an update in time. Reconnect to refresh it.";
  }
}
