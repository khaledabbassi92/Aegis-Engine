import React, { useMemo, useState } from 'react';
import { Award, Ban, RefreshCw, Search, ShieldAlert, UserCheck } from 'lucide-react';
import { dispatchServerCommand } from '../api/client';
import type { AdminPlayerRow, CatalogResponse, CommandOutput } from '../types/aegis';

interface OperativesPanelProps {
  players: AdminPlayerRow[];
  catalog: CatalogResponse | null;
  token: string | null;
  onRefresh: () => void;
}

export function OperativesPanel({
  players,
  catalog,
  token,
  onRefresh,
}: OperativesPanelProps) {
  const [search, setSearch] = useState('');
  const [selectedUser, setSelectedUser] = useState<string>('');
  const [rankId, setRankId] = useState('FIELD-OPERATIVE');
  const [rankDuration, setRankDuration] = useState('perm');
  const [rankScope, setRankScope] = useState('global');
  const [xpAmount, setXpAmount] = useState('500');
  const [modReason, setModReason] = useState('Sector conduct review');
  const [dryRun, setDryRun] = useState(false);
  const [busy, setBusy] = useState(false);
  const [actionResult, setActionResult] = useState<CommandOutput | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return players;
    return players.filter(
      (p) =>
        p.card.username.toLowerCase().includes(q) ||
        p.card.display_name.toLowerCase().includes(q) ||
        p.assignments.some((a) => a.rank_id.toLowerCase().includes(q)),
    );
  }, [players, search]);

  const activePlayer = useMemo(() => {
    if (selectedUser) {
      const hit = players.find((p) => p.card.username === selectedUser);
      if (hit) return hit;
    }
    return filtered[0] ?? null;
  }, [players, filtered, selectedUser]);

  async function execAdminCmd(cmd: string) {
    if (!token) {
      setActionError('Sign in with staff privileges to manage operators.');
      return;
    }
    setBusy(true);
    setActionError(null);
    try {
      const fullCmd = dryRun ? `${cmd} --dry-run` : cmd;
      const out = await dispatchServerCommand(token, fullCmd);
      setActionResult(out);
      onRefresh();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : 'Command execution failed');
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="grid grid-cols-1 xl:grid-cols-12 gap-6">
      {/* Left: Roster Table */}
      <div className="xl:col-span-8 bg-[#111827] border border-slate-800 rounded-xl p-5">
        <div className="flex flex-wrap items-center justify-between gap-3 mb-4">
          <div>
            <h2 className="text-base font-semibold text-slate-100">
              Persistent Operative Roster
            </h2>
            <p className="text-xs text-slate-400 mt-0.5">
              Authoritative SQLite/PostgreSQL accounts, progression curves, multi-rank clearances, and moderation records.
            </p>
          </div>
          <div className="flex items-center gap-2">
            <div className="relative">
              <Search
                className="w-3.5 h-3.5 text-slate-400 absolute left-3 top-1/2 -translate-y-1/2"
                aria-hidden="true"
              />
              <input
                type="search"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="Filter operator or rank..."
                className="pl-8 pr-3 py-1.5 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs text-slate-100 placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-emerald-500"
              />
            </div>
            <button
              type="button"
              onClick={onRefresh}
              className="p-1.5 bg-[#0B0F17] border border-slate-800 rounded-lg text-slate-300 hover:text-slate-100 hover:border-slate-700"
              title="Refresh roster"
            >
              <RefreshCw className="w-4 h-4" aria-hidden="true" />
            </button>
          </div>
        </div>

        {!token ? (
          <div className="p-6 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs text-slate-400">
            Sign in to inspect the live account roster and manage operator ranks or moderation history.
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left border-collapse text-xs">
              <thead>
                <tr className="border-b border-slate-800 text-slate-400 font-medium">
                  <th className="py-2.5 pr-3">Operator</th>
                  <th className="py-2.5 px-3">Level / XP</th>
                  <th className="py-2.5 px-3">Active Clearances</th>
                  <th className="py-2.5 px-3 text-right">Kills</th>
                  <th className="py-2.5 pl-3 text-right">Sanctions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-800/70">
                {filtered.map((row) => {
                  const isSelected = activePlayer?.card.username === row.card.username;
                  const activeRanks = [
                    ...row.card.identity.staff_roles,
                    ...row.card.identity.player_ranks,
                  ];
                  const activePunishments = row.punishments.filter((p) => !p.lifted_at).length;

                  return (
                    <tr
                      key={row.card.account_id}
                      onClick={() => setSelectedUser(row.card.username)}
                      className={`cursor-pointer transition-colors ${
                        isSelected ? 'bg-slate-800/60' : 'hover:bg-slate-800/30'
                      }`}
                    >
                      <td className="py-3 pr-3">
                        <div className="font-semibold text-slate-100">{row.card.username}</div>
                        <div className="text-[11px] font-mono text-slate-500">
                          {row.card.account_id.slice(0, 8)}
                        </div>
                      </td>
                      <td className="py-3 px-3 font-mono tabular-nums">
                        <div className="text-slate-100">
                          LVL {row.card.progression.stats.level}
                        </div>
                        <div className="text-[11px] text-slate-400">
                          {row.card.progression.stats.total_xp.toLocaleString()} XP
                        </div>
                      </td>
                      <td className="py-3 px-3">
                        <div className="flex flex-wrap gap-1.5">
                          {activeRanks.map((badge) => (
                            <span
                              key={badge.rank_id}
                              className="px-1.5 py-0.5 rounded text-[11px] font-mono border"
                              style={{
                                color: badge.color_hex,
                                borderColor: `${badge.color_hex}50`,
                                backgroundColor: `${badge.color_hex}12`,
                              }}
                            >
                              {badge.short_tag}
                            </span>
                          ))}
                        </div>
                      </td>
                      <td className="py-3 px-3 text-right font-mono tabular-nums text-slate-200">
                        {row.card.progression.stats.kills.toLocaleString()}
                      </td>
                      <td className="py-3 pl-3 text-right font-mono tabular-nums">
                        <span className={activePunishments > 0 ? 'text-amber-400' : 'text-slate-500'}>
                          {activePunishments}
                        </span>
                      </td>
                    </tr>
                  );
                })}
                {filtered.length === 0 && (
                  <tr>
                    <td colSpan={5} className="py-6 text-center text-slate-500">
                      No matching operators found.
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
        )}
      </div>

      {/* Right: Operator Inspector & Staff Actions */}
      <div className="xl:col-span-4 bg-[#111827] border border-slate-800 rounded-xl p-5 space-y-5">
        <div className="flex items-center justify-between">
          <h3 className="text-sm font-semibold text-slate-100 flex items-center gap-2">
            <UserCheck className="w-4 h-4 text-emerald-400" aria-hidden="true" />
            <span>Operator Administration</span>
          </h3>
          <label className="flex items-center gap-1.5 text-xs text-slate-300 cursor-pointer">
            <input
              type="checkbox"
              checked={dryRun}
              onChange={(e) => setDryRun(e.target.checked)}
              className="rounded border-slate-700 bg-[#0B0F17] text-emerald-500 focus:ring-emerald-500"
            />
            <span>Dry-run</span>
          </label>
        </div>

        {!activePlayer ? (
          <div className="text-xs text-slate-400">
            Select an operator from the roster to inspect clearances, adjust XP, or manage moderation status.
          </div>
        ) : (
          <div className="space-y-4">
            <div className="p-3 bg-[#0B0F17] border border-slate-800 rounded-lg">
              <div className="flex items-center justify-between">
                <span className="text-sm font-semibold text-slate-100">
                  {activePlayer.card.username}
                </span>
                <span className="text-xs font-mono tabular-nums text-emerald-400">
                  LVL {activePlayer.card.progression.stats.level}
                </span>
              </div>
              <div className="text-[11px] font-mono text-slate-400 mt-1">
                Synergies:{' '}
                {activePlayer.card.identity.unlocked_synergies.length > 0
                  ? activePlayer.card.identity.unlocked_synergies.join(', ')
                  : 'None unlocked'}
              </div>
            </div>

            {/* Rank Grant / Revoke */}
            <div className="space-y-2">
              <div className="text-xs font-medium text-slate-300 flex items-center gap-1.5">
                <Award className="w-3.5 h-3.5 text-sky-400" aria-hidden="true" />
                <span>Multi-Rank Assignment</span>
              </div>
              <select
                value={rankId}
                onChange={(e) => setRankId(e.target.value)}
                aria-label="Rank selection"
                className="w-full px-2.5 py-2 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs text-slate-100 focus:outline-none focus:ring-2 focus:ring-emerald-500"
              >
                {(catalog?.ranks ?? []).map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.id} ({r.authority_tier}, prio {r.priority})
                  </option>
                ))}
              </select>
              <div className="grid grid-cols-2 gap-2">
                <input
                  type="text"
                  value={rankDuration}
                  onChange={(e) => setRankDuration(e.target.value)}
                  placeholder="perm, 24h, 7d"
                  aria-label="Rank duration"
                  className="px-2.5 py-1.5 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs font-mono text-slate-100"
                />
                <input
                  type="text"
                  value={rankScope}
                  onChange={(e) => setRankScope(e.target.value)}
                  placeholder="global or sector-id"
                  aria-label="Rank scope"
                  className="px-2.5 py-1.5 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs font-mono text-slate-100"
                />
              </div>
              <div className="grid grid-cols-2 gap-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void execAdminCmd(
                      `/rank grant ${activePlayer.card.username} ${rankId} ${rankDuration} ${rankScope} "Console grant"`,
                    )
                  }
                  className="px-3 py-1.5 bg-emerald-600 hover:bg-emerald-500 disabled:opacity-50 text-slate-950 font-semibold text-xs rounded-lg"
                >
                  Grant Rank
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void execAdminCmd(
                      `/rank revoke ${activePlayer.card.username} ${rankId} "Console revocation" --confirm`,
                    )
                  }
                  className="px-3 py-1.5 bg-slate-800 hover:bg-slate-700 disabled:opacity-50 text-slate-100 font-medium text-xs rounded-lg"
                >
                  Revoke Rank
                </button>
              </div>
            </div>

            {/* XP Controls */}
            <div className="space-y-2 pt-3 border-t border-slate-800">
              <div className="text-xs font-medium text-slate-300">Progression Control</div>
              <div className="flex items-center gap-2">
                <input
                  type="number"
                  min={1}
                  value={xpAmount}
                  onChange={(e) => setXpAmount(e.target.value)}
                  aria-label="XP amount"
                  className="flex-1 px-2.5 py-1.5 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs font-mono tabular-nums text-slate-100"
                />
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void execAdminCmd(`/xp grant ${activePlayer.card.username} ${xpAmount}`)
                  }
                  className="px-3 py-1.5 bg-slate-800 hover:bg-slate-700 disabled:opacity-50 text-slate-100 text-xs font-medium rounded-lg whitespace-nowrap"
                >
                  Grant XP
                </button>
              </div>
            </div>

            {/* Moderation Actions */}
            <div className="space-y-2 pt-3 border-t border-slate-800">
              <div className="text-xs font-medium text-slate-300 flex items-center gap-1.5">
                <Ban className="w-3.5 h-3.5 text-red-400" aria-hidden="true" />
                <span>Moderation Sanctions</span>
              </div>
              <input
                type="text"
                value={modReason}
                onChange={(e) => setModReason(e.target.value)}
                placeholder="Audited sanction reason"
                aria-label="Moderation reason"
                className="w-full px-2.5 py-1.5 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs text-slate-100"
              />
              <div className="grid grid-cols-3 gap-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void execAdminCmd(`/warn ${activePlayer.card.username} "${modReason}"`)
                  }
                  className="px-2 py-1.5 bg-amber-600/20 hover:bg-amber-600/30 border border-amber-500/40 text-amber-200 text-xs font-medium rounded-lg"
                >
                  Warn
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void execAdminCmd(
                      `/tempban ${activePlayer.card.username} 1h "${modReason}"`,
                    )
                  }
                  className="px-2 py-1.5 bg-red-950/60 hover:bg-red-900/60 border border-red-800/70 text-red-200 text-xs font-medium rounded-lg"
                >
                  Tempban 1h
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void execAdminCmd(`/unban ${activePlayer.card.username} "${modReason}"`)
                  }
                  className="px-2 py-1.5 bg-slate-800 hover:bg-slate-700 text-slate-200 text-xs font-medium rounded-lg"
                >
                  Unban
                </button>
              </div>
            </div>

            {actionError && (
              <div className="p-2.5 bg-red-950/50 border border-red-900/70 rounded-lg text-xs text-red-200 flex items-start gap-2">
                <ShieldAlert className="w-4 h-4 shrink-0 mt-0.5" aria-hidden="true" />
                <span>{actionError}</span>
              </div>
            )}

            {actionResult && (
              <div className="p-2.5 bg-[#0B0F17] border border-slate-800 rounded-lg font-mono text-[11px] text-emerald-300 space-y-1">
                {actionResult.lines.map((line, i) => (
                  <div key={i}>{line}</div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
