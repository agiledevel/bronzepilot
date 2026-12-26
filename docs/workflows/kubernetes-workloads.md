# Browsing Kubernetes workloads

The Workloads view reads bounded Pod summaries from one explicitly selected
Kubernetes context. Credentials and Kubernetes API clients stay in the native
backend; the view receives only credential labels, a safe context label, safe
errors, and the documented Pod fields. The backend session ID is internal and is
never shown.

## Open a context

1. In Settings, import a kubeconfig with the native file picker. Choose whether
   the credential should be stored in the OS vault or kept for this session.
2. Open Workloads and select **Load saved contexts**. The app does not read
   ambient kube configuration or list contexts until this action.
3. Choose the context in **Saved Kubernetes context** and select **Open
   Kubernetes session**. The session belongs to the application shell and stays
   open while you navigate between views. The status bar names the context; it
   names no namespace until a list is applied.

## Draft and applied query

The Namespace, Label selector and Field selector fields are a draft. Typing in
them never contacts the cluster, never changes the live watch, and never changes
the title or status bar.

- **Enter** in any field, or **List Pods**, applies the draft once. The
  namespace is trimmed; blank selectors are sent as no selector.
- **Escape** in a field abandons the unsubmitted draft and restores all three
  fields from the last applied query, or from the initial values (`default`, no
  selectors) before any list. It does not list Pods, and focus stays in the field.
- The title and status bar name the **applied** context and namespace. An
  unsubmitted edit is never described as applied.

The initial namespace is `default`; the app never searches other namespaces to
infer access.

## List Pods

1. Set the namespace and, optionally, Kubernetes label and field selectors. The
   backend validates the selectors before making a request.
2. Submit with **List Pods** or **Enter**. The backend follows continuation pages
   for that session, namespace, and selector set, and returns one bounded
   snapshot. The renderer shows only name, namespace, UID, resource version,
   phase, and a readiness summary.
3. Select **Close Kubernetes session** when finished. Closing the application
   shell also closes its session.

The view distinguishes an empty namespace, a partial snapshot at a backend
limit, an unsupported Pod API, an unauthorized credential, a forbidden read,
an expired continuation, and other safe request failures. A failure names the
applied context and namespace and gives a next step, such as choosing another
namespace or a credential that can read Pods. Authentication and authorization
failures are not retried. A partial snapshot is labelled partial and cannot start
a live watch.

Navigation preserves the applied snapshot and any live updates. Returning to
the window or regaining a connection does not rerun a list. Submit the query
again to request a fresh snapshot.

## Live watch

**Start live watch** is available only for a complete snapshot. The watch belongs
to the applied query. Editing the draft leaves it running. A new submission
replaces it: the old watch is stopped, its acquisition is abandoned, and a late
result from the old query is released without being shown. Reconnect after a
stale or failed watch starts from the same applied query.

If the native stop fails, the app keeps ownership of that subscription until
its channel ends. Reconnect for the same query waits for that cleanup. Use
**Close Kubernetes session** to cancel watches owned by the session.
Applying another query abandons a reconnect still waiting for its old channel.

## Settings and Diagnostics

Settings lists saved credentials first. **Diagnostics** opens the synthetic
editor, terminal and chart checks on their own page. Those panels load only while
the page is open; Home and the Workloads view load none of them. **Back to
settings** returns to Settings and returns focus to the Diagnostics button.

## Keyboard and layout

Every control is reachable by Tab, and the Pod table is the only scrolling region
in the view; its header stays visible. The title and status bar stay in place
while rows scroll. The watch control keeps focus when its action changes, and
closing a session returns focus to the session controls. The heading and status
bar shorten long context labels when space is tight, giving the applied
namespace priority. The complete label is available to assistive technology
and in the tooltip. The status bar also shows the running Talos target and
credential mode. Failure messages wrap the full context and recovery guidance
within the view.
The browser checks require at least 14 whole Pod rows at
1280×800 and 6 at 720×480 without scrolling the window; the 1024×700 count is
recorded but not gated.

See [application IPC](../protocol/application-ipc.md#kubernetes-credential-handles-and-sessions)
for the backend contract and the [list probe evidence](../verification/milestone-1.md#f3-kubernetes-list-acceptance)
for its limits and fixture results.
