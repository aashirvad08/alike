import { memo, type FormEvent, useEffect, useMemo, useState } from "react";

import type { CatalogItem } from "../contracts/generated/CatalogItem";
import { setModelDrag } from "../lib/modelDrag";
import type { CatalogSource } from "../contracts/generated/CatalogSource";
import type { CatalogStatus } from "../contracts/generated/CatalogStatus";
import type { McpScopeKind } from "../contracts/generated/McpScopeKind";
import type { SkillInput } from "../contracts/generated/SkillInput";
import type { Skill } from "../contracts/generated/Skill";
import { useStore } from "../lib/useStore";
import type { Skills } from "../skills/skills";
import type { CatalogActions } from "./actions";
import { type Catalog, type CatalogCategory, filterCatalog, type StatusFilter, TYPE_LABELS } from "./catalog";

interface Props {
  catalog: Catalog;
  skills: Skills;
  actions: CatalogActions;
}

const CATEGORIES: readonly { category: CatalogCategory; label: string }[] = [
  { category: "all", label: "All" },
  { category: "agent", label: "Agents" },
  { category: "model", label: "Models" },
  { category: "mcpServer", label: "MCP" },
  { category: "skill", label: "Skills" },
];

const STATUS_LABELS: Record<CatalogStatus, string> = {
  installed: "Installed",
  available: "Available",
  configured: "Configured",
  unsupported: "Unsupported",
  unavailable: "Unavailable",
};

const SOURCE_LABELS: Record<CatalogSource, string> = {
  builtin: "Built in",
  local: "Found on this Mac",
  userDefined: "Added by you",
  remote: "Remote",
};

/** Discover agents, models, MCP servers and skills (⇧⌘K). Nothing here runs anything. */
export const CatalogView = memo(function CatalogView({ catalog, skills, actions }: Props) {
  const { items, loading, error, warnings } = useStore(catalog);
  const { skills: skillList } = useStore(skills);
  const [text, setText] = useState("");
  const [category, setCategory] = useState<CatalogCategory>("all");
  const [status, setStatus] = useState<StatusFilter>("any");
  const [open, setOpen] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | "new" | null>(null);

  useEffect(() => {
    // Opened with ⇧⌘K it is loading already; restored at startup it is not.
    const { items: loaded, loading: busy } = catalog.get();
    if (loaded === null && !busy) void catalog.load();
    if (skills.get().skills === null) void skills.load();
  }, [catalog, skills]);

  const shown = useMemo(() => filterCatalog(items ?? [], { text, category, status }), [items, text, category, status]);
  const editingSkill = editing && editing !== "new" ? skillList?.find((s) => s.skill.id === editing)?.skill : undefined;

  return (
    <div className="agents catalog">
      <header className="explorer-header">
        <span className="explorer-title">Catalog</span>
        <button type="button" className="icon-button" title="New skill" aria-label="New skill" disabled={editing !== null} onClick={() => setEditing("new")}>
          +
        </button>
        <button type="button" className="icon-button" title="Look again" aria-label="Refresh the catalog" onClick={() => actions.refreshCatalog()}>
          ↻
        </button>
      </header>

      <div className="search-field catalog-search">
        <input
          className="search-input"
          type="search"
          placeholder="Search the catalog"
          aria-label="Search the catalog"
          spellCheck={false}
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
        <select className="catalog-status" value={status} aria-label="Status filter" onChange={(e) => setStatus(e.target.value as StatusFilter)}>
          <option value="any">Any status</option>
          <option value="usable">Ready to use</option>
          <option value="installed">Installed</option>
          <option value="configured">Configured</option>
        </select>
      </div>
      <div className="catalog-filters" role="group" aria-label="Category">
        {CATEGORIES.map((c) => (
          <button
            key={c.category}
            type="button"
            aria-pressed={category === c.category}
            className={category === c.category ? "search-option search-option-on" : "search-option"}
            onClick={() => setCategory(c.category)}
          >
            {c.label}
          </button>
        ))}
      </div>
      {error && (
        <p className="agents-note agents-error" role="alert">
          {error}
        </p>
      )}
      {warnings.map((w) => (
        <p key={w} className="agents-note agents-note-warning">
          {w}
        </p>
      ))}
      {editing !== null && (
        <SkillForm
          // Another skill's form starts with that skill, not this one's text.
          key={editing}
          initial={editingSkill ?? null}
          onSave={async (input) => {
            const saved = editingSkill ? await actions.updateSkill(editingSkill.id, input) : await actions.addSkill(input);
            if (saved) setEditing(null);
          }}
          onCancel={() => setEditing(null)}
        />
      )}
      {items === null && loading && <p className="agents-note">Loading the catalog…</p>}
      {items !== null && shown.length === 0 && <p className="agents-note">Nothing matches.</p>}
      <ul className="agents-list" aria-label="Catalog items">
        {shown.map((item) => (
          <CatalogRow
            key={item.id}
            item={item}
            open={open === item.id}
            onToggle={() => setOpen(open === item.id ? null : item.id)}
            onEditSkill={(id) => setEditing(id)}
            actions={actions}
          />
        ))}
      </ul>
    </div>
  );
});

function statusClass(status: CatalogStatus): string {
  return status === "installed" || status === "configured" ? "agent-status agent-status-running" : "agent-status";
}

function CatalogRow({
  item,
  open,
  onToggle,
  onEditSkill,
  actions,
}: {
  item: CatalogItem;
  open: boolean;
  onToggle: () => void;
  onEditSkill: (id: string) => void;
  actions: CatalogActions;
}) {
  const by = item.details.kind === "model" ? item.details.providerName : item.publisher;
  const d = item.details;
  // A model that is ready can be dragged onto the terminal to open it.
  const draggable = d.kind === "model" && item.status === "configured";
  return (
    <li
      className={draggable ? "agent catalog-item catalog-draggable" : "agent catalog-item"}
      aria-label={`${item.displayName} ${TYPE_LABELS[item.type]}`}
      draggable={draggable}
      title={draggable ? "Drag onto the terminal to open it" : undefined}
      onDragStart={(e) => {
        if (d.kind !== "model") return;
        setModelDrag(e.dataTransfer, { provider: d.provider, model: d.model, name: item.displayName });
        e.dataTransfer.effectAllowed = "copy";
      }}
    >
      <button type="button" className="catalog-row" aria-expanded={open} onClick={onToggle}>
        <span className="agent-heading">
          <span className="agent-name">{item.displayName}</span>
          <span className={statusClass(item.status)}>{STATUS_LABELS[item.status]}</span>
        </span>
        {item.description && (
          <span className="agent-description catalog-description" title={item.description}>
            {item.description}
          </span>
        )}
        <span className="agent-hint">
          {TYPE_LABELS[item.type]}
          {by && ` · ${by}`}
        </span>
      </button>
      {open && <CatalogDetails item={item} onEditSkill={onEditSkill} actions={actions} />}
    </li>
  );
}

function CatalogDetails({ item, onEditSkill, actions }: { item: CatalogItem; onEditSkill: (id: string) => void; actions: CatalogActions }) {
  const d = item.details;
  return (
    <div className="agent-changes catalog-details">
      {item.statusDetail && <p className="agent-approval">{item.statusDetail}</p>}
      <dl className="catalog-facts" title={item.id}>
        <dt>Source</dt>
        <dd>{SOURCE_LABELS[item.source]}</dd>
        {item.publisher && (
          <>
            <dt>Publisher</dt>
            <dd>{item.publisher}</dd>
          </>
        )}
        {d.kind === "model" && (
          <>
            <dt>Provider</dt>
            <dd>{d.providerName}</dd>
            <dt>Model id</dt>
            <dd>
              <code>{d.model}</code>
            </dd>
          </>
        )}
        {d.kind === "agent" && d.executable && (
          <>
            <dt>Program</dt>
            <dd>
              <code>{d.executable}</code>
            </dd>
          </>
        )}
        {item.catalogVersion && (
          <>
            <dt>Catalog version</dt>
            <dd>{item.catalogVersion}</dd>
          </>
        )}
        {item.softwareVersion && (
          <>
            <dt>Version</dt>
            <dd>{item.softwareVersion}</dd>
          </>
        )}
      </dl>
      {item.capabilities.length > 0 && <p className="agent-approval">Can: {item.capabilities.join(" · ")}</p>}
      {item.requirements.length > 0 && <p className="agent-approval">Needs: {item.requirements.join(" · ")}</p>}
      {item.tags.length > 0 && <p className="agent-approval">Tags: {item.tags.join(", ")}</p>}
      <div className="agent-actions">
        {d.kind === "agent" &&
          (item.status === "installed" ? (
            <button type="button" className="agent-action-main" onClick={() => actions.openAgent(d.agent)}>
              Open in Agents
            </button>
          ) : (
            <span className="agent-hint">Not installed · install it yourself, then refresh</span>
          ))}
        {d.kind === "provider" && (
          <button type="button" className="agent-action-main" onClick={() => actions.configureProvider(d.provider)}>
            Set up in Models
          </button>
        )}
        {d.kind === "model" &&
          (item.status === "configured" ? (
            <>
              <button type="button" className="agent-action-main" onClick={() => actions.launchModel(d.provider, d.model)}>
                Open in a terminal
              </button>
              <button type="button" onClick={() => actions.chooseModel(d.provider, d.model)}>
                Use for the next launch
              </button>
            </>
          ) : (
            <button type="button" className="agent-action-main" onClick={() => actions.configureProvider(d.provider)}>
              Set up {d.providerName}
            </button>
          ))}
        {d.kind === "mcpServer" && (
          <>
            {d.enabled && d.scope.kind === "session" && item.status === "configured" && (
              <button type="button" onClick={() => actions.attachMcp(d.server)}>
                Attach to the next launch
              </button>
            )}
            <button type="button" onClick={() => actions.setMcpServerEnabled(d.server, !d.enabled)}>
              {d.enabled ? "Disable" : "Enable"}
            </button>
            <button type="button" onClick={() => actions.configureMcp(d.server)}>
              Configure in MCP
            </button>
          </>
        )}
        {d.kind === "skill" && (
          <>
            {d.scope.kind === "session" && item.status === "installed" && (
              <button type="button" onClick={() => actions.attachSkill(d.skill)}>
                Attach to the next launch
              </button>
            )}
            {d.source === "user" && (
              <>
                <button type="button" onClick={() => onEditSkill(d.skill)}>
                  Edit
                </button>
                <button type="button" onClick={() => actions.removeSkill(d.skill)}>
                  Remove
                </button>
              </>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function SkillForm({ initial, onSave, onCancel }: { initial: Skill | null; onSave: (input: SkillInput) => Promise<void>; onCancel: () => void }) {
  const [name, setName] = useState(initial?.name ?? "");
  const [description, setDescription] = useState(initial?.description ?? "");
  const [instructions, setInstructions] = useState(initial?.instructions ?? "");
  const [tools, setTools] = useState(initial?.allowedTools.join(", ") ?? "");
  const [scope, setScope] = useState<McpScopeKind>(initial?.scope.kind ?? "session");
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    await onSave({
      name,
      description,
      instructions,
      allowedTools: tools
        .split(",")
        .map((t) => t.trim())
        .filter(Boolean),
      scope,
    });
  };
  return (
    <form className="mcp-form catalog-skill-form" aria-label={initial ? `Edit ${initial.name}` : "New skill"} onSubmit={(e) => void submit(e)}>
      <label>
        Name
        <input className="model-input" value={name} onChange={(e) => setName(e.target.value)} aria-label="Skill name" />
      </label>
      <label>
        Description
        <input className="model-input" value={description} onChange={(e) => setDescription(e.target.value)} aria-label="Skill description" />
      </label>
      <label>
        Instructions (text the agent is given; never a secret)
        <textarea className="model-input mcp-args" rows={6} value={instructions} onChange={(e) => setInstructions(e.target.value)} aria-label="Skill instructions" />
      </label>
      <label>
        Suggested tools, comma separated (shown only; never granted)
        <input className="model-input" value={tools} spellCheck={false} onChange={(e) => setTools(e.target.value)} aria-label="Suggested tools" />
      </label>
      <label>
        Attach to
        <select className="model-select" value={scope} onChange={(e) => setScope(e.target.value as McpScopeKind)} aria-label="Skill scope">
          <option value="session">Only when chosen at launch</option>
          <option value="workspace">New sessions in this folder</option>
          <option value="global">Every new session</option>
        </select>
      </label>
      <div className="agent-actions">
        <button type="submit" disabled={!name.trim() || !instructions.trim()}>
          {initial ? "Save" : "Add"}
        </button>
        <button type="button" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}
