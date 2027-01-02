<script lang="ts">
  import { onMount } from "svelte";
  import { listBrains } from "../../ipc/brain";
  import type { BrainSummary } from "../../ipc/brain-types";
  import { isLocalEndpoint } from "../brains/brains-model";
  import {
    localHerdConfigGet,
    localHerdConfigSet,
    localHerdConfigSync,
    localHerdCreate,
    type CreateLocalHerdResult,
    type LocalHerdConfigInfo,
  } from "../../ipc/fleet";

  let {
    onClose = null,
    onCreated = null,
  }: {
    onClose?: (() => void) | null;
    onCreated?: ((res: CreateLocalHerdResult) => void) | null;
  } = $props();

  type StartupMode = "provision" | "server" | "team";

  let config = $state<LocalHerdConfigInfo | null>(null);
  let brains = $state<BrainSummary[]>([]);
  let loadError = $state<string | null>(null);
  let editingRepo = $state(false);
  let repoUrlDraft = $state("");
  let repoDirDraft = $state("");
  let savingRepo = $state(false);
  let repoErr = $state<string | null>(null);
  let syncing = $state(false);
  let syncMsg = $state<string | null>(null);
  let syncErr = $state<string | null>(null);

  let name = $state("");
  let nameTouched = $state(false);
  let operator = $state("");
  let operatorTouched = $state(false);
  let selectedRoles = $state<string[]>([]);
  let rolesCustomInitialized = $state(false);

  let brainPreset = $state("default");
  let customBrainName = $state("gbrain");
  let customBrainUrl = $state("");
  let brainRequired = $state(true);

  let syncFirst = $state(true);
  let startupMode = $state<StartupMode>("provision");

  let busy = $state(false);
  let submitErr = $state<string | null>(null);
  let created = $state<CreateLocalHerdResult | null>(null);

  const errText = (e: unknown): string => (typeof e === "string" ? e : e instanceof Error ? e.message : "failed");

  const SLUG_RE = /^[a-z0-9][a-z0-9-]{0,47}$/;
  const BRAIN_NAME_RE = /^[A-Za-z0-9_.-]{1,128}$/;
  const FORBIDDEN_OP_RE = /["'\\$`|&;<>]/;

  const hasControlChar = (s: string): boolean => {
    for (let i = 0; i < s.length; i++) {
      const code = s.charCodeAt(i);
      if (code < 32 || code === 127) return true;
    }
    return false;
  };

  const trimmedName = $derived(name.trim());
  const trimmedOperator = $derived(operator.trim());

  const nameError = $derived.by((): string | null => {
    if (!trimmedName) return nameTouched ? "Herd name is required." : null;
    if (!SLUG_RE.test(trimmedName)) {
      return "Use lowercase letters, digits, and dashes (start with a letter or digit, max 48 chars).";
    }
    if (config?.existingHerds.includes(trimmedName)) {
      return `Local herd "${trimmedName}" already exists.`;
    }
    return null;
  });

  const operatorError = $derived.by((): string | null => {
    if (!trimmedOperator) return operatorTouched ? "Operator name is required." : null;
    if (trimmedOperator.length > 80) return "Operator name must be 80 characters or fewer.";
    if (FORBIDDEN_OP_RE.test(trimmedOperator) || hasControlChar(trimmedOperator)) {
      return "Operator name cannot contain quotes or shell characters (\" ' \\ $ ` | & ; < >).";
    }
    return null;
  });

  const httpBrains = $derived(brains.filter((b) => b.transport === "http" && /^https?:\/\//i.test(b.endpoint)));

  const resolvedBrain = $derived.by((): { name: string; url: string; isDefault: boolean } => {
    if (brainPreset === "default") {
      return {
        name: config?.defaultBrainName ?? "local-brain",
        url: config?.defaultBrainUrl ?? "http://127.0.0.1:8080/mcp",
        isDefault: true,
      };
    }
    if (brainPreset === "custom") {
      return {
        name: customBrainName.trim(),
        url: customBrainUrl.trim(),
        isDefault: false,
      };
    }
    const found = httpBrains.find((b) => `brain:${b.id}` === brainPreset);
    if (found) {
      return {
        name: found.name.replace(/[^A-Za-z0-9_.-]+/g, "-").replace(/^-+/, "") || "brain",
        url: found.endpoint.trim(),
        isDefault: false,
      };
    }
    return {
      name: config?.defaultBrainName ?? "local-brain",
      url: config?.defaultBrainUrl ?? "http://127.0.0.1:8080/mcp",
      isDefault: true,
    };
  });

  const brainError = $derived.by((): string | null => {
    if (brainPreset !== "custom") return null;
    if (!resolvedBrain.name || resolvedBrain.name.startsWith("-") || !BRAIN_NAME_RE.test(resolvedBrain.name)) {
      return "Brain MCP name must use [A-Za-z0-9_.-] and cannot start with '-'.";
    }
    if (!/^https?:\/\/\S+$/i.test(resolvedBrain.url)) {
      return "Brain URL must start with http:// or https:// without spaces.";
    }
    return null;
  });

  const rolesError = $derived(
    config && config.cloned && config.roles.length > 0 && selectedRoles.length === 0
      ? "Select at least one role from Teams/team.roles."
      : null,
  );

  const canCreate = $derived(
    config !== null &&
      config.herdrInstalled &&
      !busy &&
      !syncing &&
      !savingRepo &&
      (config.cloned || Boolean(config.repoUrl)) &&
      trimmedName.length > 0 &&
      trimmedOperator.length > 0 &&
      nameError === null &&
      operatorError === null &&
      brainError === null &&
      rolesError === null,
  );

  function applyConfig(next: LocalHerdConfigInfo): void {
    config = next;
    if (!editingRepo) {
      repoUrlDraft = next.repoUrl;
      repoDirDraft = next.repoDir;
    }
    if (!operatorTouched && !operator.trim() && next.defaultOperator) {
      operator = next.defaultOperator;
    }
    if (!rolesCustomInitialized && next.roles.length > 0) {
      selectedRoles = next.roles.map((r) => r.name);
      rolesCustomInitialized = true;
    }
    if (!next.cloned) {
      syncFirst = Boolean(next.repoUrl);
    }
  }

  function toggleRole(roleName: string): void {
    rolesCustomInitialized = true;
    if (selectedRoles.includes(roleName)) {
      selectedRoles = selectedRoles.filter((r) => r !== roleName);
    } else {
      const order = config?.roles.map((r) => r.name) ?? [];
      const set = new Set([...selectedRoles, roleName]);
      selectedRoles = order.filter((r) => set.has(r));
    }
  }

  async function loadInitial(): Promise<void> {
    try {
      const [cfg, brainList] = await Promise.all([
        localHerdConfigGet(),
        listBrains().catch(() => [] as BrainSummary[]),
      ]);
      brains = brainList;
      applyConfig(cfg);
      syncFirst = false;
      if (!cfg.cloned && !cfg.repoUrl) {
        editingRepo = true;
      }
      loadError = null;
    } catch (e) {
      loadError = errText(e);
    }
  }

  async function saveRepoConfig(): Promise<void> {
    savingRepo = true;
    repoErr = null;
    try {
      const next = await localHerdConfigSet({
        repoUrl: repoUrlDraft.trim(),
        repoDir: repoDirDraft.trim(),
      });
      editingRepo = false;
      applyConfig(next);
    } catch (e) {
      repoErr = errText(e);
    } finally {
      savingRepo = false;
    }
  }

  async function syncRepo(): Promise<void> {
    syncing = true;
    syncErr = null;
    syncMsg = null;
    try {
      const res = await localHerdConfigSync();
      syncMsg = res.note;
      applyConfig(res.config);
    } catch (e) {
      syncErr = errText(e);
    } finally {
      syncing = false;
    }
  }

  async function submit(): Promise<void> {
    nameTouched = true;
    operatorTouched = true;
    if (!canCreate || !config) return;
    busy = true;
    submitErr = null;
    created = null;
    try {
      const rolesPayload =
        config.cloned && config.roles.length > 0 && selectedRoles.length < config.roles.length
          ? selectedRoles
          : null;
      const sendCustomBrain = !resolvedBrain.isDefault || !brainRequired;
      const res = await localHerdCreate({
        name: trimmedName,
        operator: trimmedOperator,
        roles: rolesPayload,
        brainName: sendCustomBrain ? resolvedBrain.name : null,
        brainUrl: sendCustomBrain ? resolvedBrain.url : null,
        brainRequired: sendCustomBrain ? brainRequired : null,
        syncFirst: !config.cloned || syncFirst,
        startServer: startupMode === "server" || startupMode === "team",
        startTeam: startupMode === "team",
      });
      created = res;
      name = "";
      nameTouched = false;
      const updatedCfg = await localHerdConfigGet().catch(() => null);
      if (updatedCfg) applyConfig(updatedCfg);
      onCreated?.(res);
    } catch (e) {
      submitErr = errText(e);
    } finally {
      busy = false;
    }
  }

  onMount(() => void loadInitial());
</script>

<section class="lhc" data-testid="local-herd-create" aria-label="Create local herd">
  <header class="lhc-head">
    <h3 class="lhc-title">New local herd</h3>
    <span class="lhc-sub">from fleet-config repo</span>
    <span class="lhc-spacer"></span>
    {#if onClose}
      <button type="button" class="lhc-btn" onclick={onClose} aria-label="Close new local herd panel" data-testid="lhc-close">✕</button>
    {/if}
  </header>

  {#if loadError}
    <p class="lhc-err" data-testid="lhc-load-error">Could not inspect local herd config: {loadError}</p>
  {:else if !config}
    <p class="lhc-note">Inspecting fleet-config checkout…</p>
  {:else}
    <div class="lhc-repo" data-testid="lhc-repo-bar">
      <div class="lhc-repo-meta">
        <span class="lhc-repo-slug">{config.repoSlug || "Fleet config repo"}</span>
        {#if config.cloned}
          <span class="lhc-tag ok">cloned</span>
          {#if config.branch}<span class="lhc-mono">{config.branch}{#if config.headShort}@{config.headShort}{/if}</span>{/if}
          {#if config.dirty}<span class="lhc-tag warn">dirty</span>{/if}
        {:else}
          <span class="lhc-tag warn">{config.repoUrl ? "not cloned yet" : "configure repo"}</span>
        {/if}
        <button
          type="button"
          class="lhc-btn"
          onclick={() => {
            repoErr = null;
            repoUrlDraft = config!.repoUrl;
            repoDirDraft = config!.repoDir;
            editingRepo = !editingRepo;
          }}
          disabled={syncing || busy}
          data-testid="lhc-edit-repo"
        >{editingRepo ? "Cancel" : "Configure"}</button>
        {#if config.cloned || config.repoUrl}
          <button
            type="button"
            class="lhc-btn lhc-sync-btn"
            onclick={() => void syncRepo()}
            disabled={syncing || busy}
            data-testid="lhc-sync"
          >{syncing ? "Syncing…" : config.cloned ? "Pull latest" : "Clone repo"}</button>
        {/if}
      </div>
      {#if editingRepo}
        <div class="lhc-grid lhc-brain-custom" data-testid="lhc-repo-editor">
          <label class="lhc-field">
            <span>Git repo URL (SSH or HTTPS)</span>
            <input
              type="text"
              bind:value={repoUrlDraft}
              placeholder="https://github.com/<owner>/herdr-fleet-local.git"
              autocomplete="off"
              spellcheck="false"
              data-testid="lhc-repo-url-input"
            />
          </label>
          <label class="lhc-field">
            <span>Local checkout path (under ~)</span>
            <input
              type="text"
              bind:value={repoDirDraft}
              placeholder="~/Github/herdr-fleet-local"
              autocomplete="off"
              spellcheck="false"
              data-testid="lhc-repo-dir-input"
            />
          </label>
        </div>
        <div class="lhc-actions">
          <button
            type="button"
            class="lhc-btn primary"
            onclick={() => void saveRepoConfig()}
            disabled={savingRepo}
            data-testid="lhc-repo-save"
          >{savingRepo ? "Saving…" : "Save repo"}</button>
        </div>
        {#if repoErr}<div class="lhc-err" data-testid="lhc-repo-err">{repoErr}</div>{/if}
      {:else}
        <div class="lhc-mono lhc-path" title={config.repoDir}>{config.repoDir}</div>
      {/if}
      {#if syncMsg}<div class="lhc-ok" data-testid="lhc-sync-msg">{syncMsg}</div>{/if}
      {#if syncErr}<div class="lhc-err" data-testid="lhc-sync-err">{syncErr}</div>{/if}
    </div>

    {#if !config.herdrInstalled}
      <p class="lhc-err" data-testid="lhc-no-herdr"><code>herdr</code> is not installed on this Mac (install with <code>brew install herdr</code>).</p>
    {/if}

    <div class="lhc-grid">
      <label class="lhc-field">
        <span>Herd name</span>
        <input
          type="text"
          bind:value={name}
          onblur={() => (nameTouched = true)}
          placeholder="e.g. review"
          autocomplete="off"
          spellcheck="false"
          data-testid="lhc-name"
        />
      </label>

      <label class="lhc-field">
        <span>Operator</span>
        <input
          type="text"
          bind:value={operator}
          onblur={() => (operatorTouched = true)}
          placeholder="Full Name"
          autocomplete="off"
          data-testid="lhc-operator"
        />
      </label>
    </div>

    {#if trimmedName}
      <div class="lhc-preview lhc-mono" data-testid="lhc-preview">
        Herd-{trimmedName} · ~/herd-{trimmedName} · ~/.config/herd/herds/{trimmedName}.env
      </div>
    {/if}
    {#if nameError}<p class="lhc-err" data-testid="lhc-name-err">{nameError}</p>{/if}
    {#if operatorError}<p class="lhc-err" data-testid="lhc-operator-err">{operatorError}</p>{/if}

    <fieldset class="lhc-box">
      <legend>Roster ({config.cloned ? `${selectedRoles.length}/${config.roles.length}` : "default from repo"})</legend>
      {#if config.cloned && config.roles.length > 0}
        <div class="lhc-roles">
          {#each config.roles as r (r.name)}
            <label class="lhc-role">
              <input
                type="checkbox"
                checked={selectedRoles.includes(r.name)}
                onchange={() => toggleRole(r.name)}
                data-testid="lhc-role-{r.name}"
              />
              <span class="lhc-role-name">{r.name}</span>
              <span class="lhc-role-meta">{r.model}{#if r.effort && r.effort !== "-"} · {r.effort}{/if}{#if r.fast} · fast{/if}</span>
            </label>
          {/each}
        </div>
        {#if rolesError}<p class="lhc-err" data-testid="lhc-roles-err">{rolesError}</p>{/if}
      {:else}
        <p class="lhc-note">Uses the default <code>Teams/team.roles</code> roster once your fleet-config repo is cloned.</p>
      {/if}
    </fieldset>

    <fieldset class="lhc-box">
      <legend>Brain</legend>
      <select bind:value={brainPreset} class="lhc-select" aria-label="Brain preset" data-testid="lhc-brain-select">
        <option value="default">{config.defaultBrainName} ({config.defaultBrainUrl})</option>
        {#each httpBrains as b (b.id)}
          <option value={`brain:${b.id}`}>{b.name} — {b.endpoint}{isLocalEndpoint(b.endpoint) ? " [local]" : ""}</option>
        {/each}
        <option value="custom">Custom brain URL…</option>
      </select>

      {#if brainPreset === "custom"}
        <div class="lhc-grid lhc-brain-custom">
          <label class="lhc-field">
            <span>Brain MCP name</span>
            <input type="text" bind:value={customBrainName} autocomplete="off" spellcheck="false" data-testid="lhc-brain-name" />
          </label>
          <label class="lhc-field">
            <span>Brain MCP URL</span>
            <input type="text" bind:value={customBrainUrl} placeholder="http://127.0.0.1:8080/mcp" autocomplete="off" spellcheck="false" data-testid="lhc-brain-url" />
          </label>
        </div>
      {/if}

      <label class="lhc-check">
        <input type="checkbox" bind:checked={brainRequired} data-testid="lhc-brain-required" />
        <span>Require brain before server/team start (<code>BRAIN_REQUIRED=1</code>)</span>
      </label>
      {#if brainError}<p class="lhc-err" data-testid="lhc-brain-err">{brainError}</p>{/if}
    </fieldset>

    <fieldset class="lhc-box">
      <legend>Startup &amp; sync</legend>
      <label class="lhc-check">
        <input
          type="checkbox"
          bind:checked={syncFirst}
          disabled={!config.cloned || !config.repoUrl}
          data-testid="lhc-sync-first"
        />
        <span>Pull latest fleet-config repo before creating{!config.cloned && config.repoUrl ? " (required until cloned)" : ""}</span>
      </label>
      <div class="lhc-startup-opts">
        <label class="lhc-radio">
          <input type="radio" name="lhc-startup" value="provision" bind:group={startupMode} data-testid="lhc-mode-provision" />
          <span>Provision only</span>
        </label>
        <label class="lhc-radio">
          <input type="radio" name="lhc-startup" value="server" bind:group={startupMode} data-testid="lhc-mode-server" />
          <span>Start Herdr server</span>
        </label>
        <label class="lhc-radio">
          <input type="radio" name="lhc-startup" value="team" bind:group={startupMode} data-testid="lhc-mode-team" />
          <span>Start server + team</span>
        </label>
      </div>
      {#if startupMode === "team"}
        <p class="lhc-note">First-time <code>team up</code> may pause at Claude Code’s folder-trust prompt in <code>~/herd-&lt;name&gt;/Projects</code>.</p>
      {/if}
    </fieldset>

    {#if submitErr}<p class="lhc-err" data-testid="lhc-submit-err">{submitErr}</p>{/if}

    {#if created}
      <div class="lhc-created" data-testid="lhc-created">
        <div class="lhc-ok">
          Created local herd <strong>{created.name}</strong> ({created.session}) at <code>{created.homeDir}</code>.
          {#if created.startedTeam} Server and team started.{:else if created.startedServer} Herdr server started.{/if}
        </div>
        {#each created.warnings as w, i (i)}
          <div class="lhc-warn">{w}</div>
        {/each}
      </div>
    {/if}

    <div class="lhc-actions">
      <button
        type="button"
        class="lhc-btn primary"
        onclick={() => void submit()}
        disabled={!canCreate}
        data-testid="lhc-submit"
      >{busy ? "Creating…" : "Create herd"}</button>
      {#if onClose}
        <button type="button" class="lhc-btn" onclick={onClose} disabled={busy}>Cancel</button>
      {/if}
    </div>
  {/if}
</section>

<style>
  .lhc {
    display: flex;
    flex-direction: column;
    gap: 9px;
    margin: 12px;
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg-side);
    color: var(--fg);
    max-width: 720px;
  }
  .lhc-head {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }
  .lhc-title {
    margin: 0;
    font-size: 1em;
    font-weight: 650;
  }
  .lhc-sub {
    font-size: 0.78em;
    color: var(--fg-dim);
    font-family: var(--font-mono);
  }
  .lhc-spacer {
    flex: 1;
  }
  .lhc-repo {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 7px 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--panel-elev);
  }
  .lhc-repo-meta {
    display: flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
  }
  .lhc-repo-slug {
    font-weight: 600;
    font-size: 0.85em;
  }
  .lhc-sync-btn {
    margin-left: auto;
  }
  .lhc-tag {
    font-size: 0.72em;
    padding: 0 6px;
    border-radius: 999px;
    border: 1px solid currentColor;
  }
  .lhc-tag.ok {
    color: var(--ok);
  }
  .lhc-tag.warn {
    color: var(--warn);
  }
  .lhc-mono {
    font-family: var(--font-mono);
    font-size: 0.75em;
    color: var(--fg-dim);
  }
  .lhc-path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .lhc-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
    gap: 8px;
  }
  .lhc-field {
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 0.8em;
    color: var(--fg-dim);
  }
  .lhc-field input,
  .lhc-select {
    font: inherit;
    padding: 4px 8px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg);
  }
  .lhc-preview {
    padding: 4px 8px;
    border-radius: 5px;
    background: var(--panel-elev);
  }
  .lhc-box {
    display: flex;
    flex-direction: column;
    gap: 6px;
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 7px 10px 9px;
    margin: 0;
  }
  .lhc-box legend {
    font-size: 0.78em;
    color: var(--fg-dim);
    padding: 0 4px;
  }
  .lhc-roles {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(195px, 1fr));
    gap: 5px;
  }
  .lhc-role {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 0.82em;
    padding: 3px 6px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    cursor: pointer;
  }
  .lhc-role-name {
    font-weight: 550;
  }
  .lhc-role-meta {
    margin-left: auto;
    font-size: 0.8em;
    color: var(--fg-dim);
    font-family: var(--font-mono);
  }
  .lhc-brain-custom {
    margin-top: 2px;
  }
  .lhc-check,
  .lhc-radio {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 0.82em;
    cursor: pointer;
  }
  .lhc-startup-opts {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
  }
  .lhc-btn {
    font: inherit;
    font-size: 0.8em;
    padding: 3px 11px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--fg);
    cursor: pointer;
  }
  .lhc-btn:hover:not(:disabled) {
    border-color: var(--accent);
  }
  .lhc-btn.primary {
    border-color: var(--accent);
    background: var(--row-active);
    font-weight: 600;
  }
  .lhc-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .lhc-actions {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .lhc-note {
    margin: 0;
    font-size: 0.8em;
    color: var(--fg-dim);
  }
  .lhc-err {
    margin: 0;
    font-size: 0.8em;
    color: var(--danger);
  }
  .lhc-warn {
    margin: 0;
    font-size: 0.8em;
    color: var(--warn);
  }
  .lhc-ok {
    margin: 0;
    font-size: 0.8em;
    color: var(--ok);
  }
  .lhc-created {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 7px 9px;
    border: 1px solid var(--ok);
    border-radius: 6px;
    background: var(--panel-elev);
  }
</style>
