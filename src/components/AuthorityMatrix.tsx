import React, { useState } from 'react';
import { CheckCircle2, GitMerge, Lock, Shield, Sparkles, XCircle } from 'lucide-react';
import { evaluateRankPermission } from '../api/client';
import type {
  AdminPlayerRow,
  CatalogResponse,
  RankDefinition,
  RankEvaluationResponse,
  ServerInstanceRecord,
} from '../types/aegis';

interface AuthorityMatrixProps {
  catalog: CatalogResponse | null;
  players: AdminPlayerRow[];
  servers: ServerInstanceRecord[];
  token: string | null;
  defaultUsername: string;
}

const COMMON_PERMISSION_NODES = [
  'gameplay.queue.priority',
  'weapon.unlock.tier2',
  'mod.inspect',
  'mod.kick',
  'mod.ban.temp',
  'mod.ban.perm',
  'admin.rank.grant',
  'admin.wave.control',
  'admin.zombie.spawn',
  'server.reload',
  'server.shutdown',
];

function RankCard({ rank }: { rank: RankDefinition }) {
  return (
    <div className="bg-[#0B0F17] border border-slate-800 rounded-lg p-4">
      <div className="flex items-start justify-between gap-3">
        <div>
          <div className="flex items-center gap-2">
            <span
              className="px-1.5 py-0.5 rounded text-[11px] font-mono font-semibold border"
              style={{
                color: rank.color_hex,
                borderColor: `${rank.color_hex}55`,
                backgroundColor: `${rank.color_hex}14`,
              }}
            >
              {rank.short_tag}
            </span>
            <h4 className="text-sm font-semibold text-slate-100">{rank.display_name}</h4>
          </div>
          <div className="text-xs font-mono text-slate-400 mt-1">{rank.id}</div>
        </div>
        <div className="text-right text-xs font-mono tabular-nums text-slate-300">
          <div>PRIO {rank.priority}</div>
          {rank.min_level_requirement !== null && (
            <div className="text-amber-400">REQ LVL {rank.min_level_requirement}</div>
          )}
        </div>
      </div>

      <p className="text-xs text-slate-400 mt-2.5">{rank.description}</p>

      {rank.inherits_from.length > 0 && (
        <div className="mt-3 flex items-center gap-1.5 text-[11px] font-mono text-slate-300">
          <GitMerge className="w-3.5 h-3.5 text-slate-400 shrink-0" aria-hidden="true" />
          <span>Inherits: {rank.inherits_from.join(', ')}</span>
        </div>
      )}

      <div className="mt-3 pt-2.5 border-t border-slate-800/80 space-y-1">
        {rank.permissions.map((rule, idx) => (
          <div
            key={`${rank.id}-${rule.node}-${idx}`}
            className="flex items-center justify-between gap-2 text-[11px] font-mono"
          >
            <span
              className={
                rule.effect === 'deny' ? 'text-red-400 truncate' : 'text-emerald-300 truncate'
              }
            >
              {rule.effect === 'deny' ? 'DENY ' : 'ALLOW '}
              {rule.node}
            </span>
            <span className="text-slate-500 shrink-0">
              {rule.scope_server_id ?? 'global'}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}

export function AuthorityMatrix({
  catalog,
  players,
  servers,
  token,
  defaultUsername,
}: AuthorityMatrixProps) {
  const [evalUsername, setEvalUsername] = useState(defaultUsername);
  const [evalNode, setEvalNode] = useState('mod.ban.perm');
  const [evalServerId, setEvalServerId] = useState('sector-01-alpha');
  const [evalResult, setEvalResult] = useState<RankEvaluationResponse | null>(null);
  const [evalError, setEvalError] = useState<string | null>(null);
  const [evaluating, setEvaluating] = useState(false);

  const playerRanks = (catalog?.ranks ?? [])
    .filter((r) => r.authority_tier === 'player_identity')
    .sort((a, b) => a.priority - b.priority);
  const staffRanks = (catalog?.ranks ?? [])
    .filter((r) => r.authority_tier === 'staff')
    .sort((a, b) => a.priority - b.priority);

  async function handleEvaluate(e: React.FormEvent) {
    e.preventDefault();
    if (!token) {
      setEvalError('Sign in first to evaluate live Privilege Firewall permissions.');
      return;
    }
    setEvaluating(true);
    setEvalError(null);
    try {
      const res = await evaluateRankPermission(token, {
        username: evalUsername.trim(),
        permission_node: evalNode.trim(),
        server_id: evalServerId.trim() || undefined,
      });
      setEvalResult(res);
    } catch (err) {
      setEvalError(err instanceof Error ? err.message : 'Evaluation failed');
      setEvalResult(null);
    } finally {
      setEvaluating(false);
    }
  }

  return (
    <div className="space-y-6">
      {/* Live Privilege Firewall Evaluator */}
      <div className="bg-[#111827] border border-slate-800 rounded-xl p-5">
        <div className="flex flex-wrap items-start justify-between gap-4 mb-4">
          <div>
            <h2 className="text-base font-semibold text-slate-100 flex items-center gap-2">
              <Lock className="w-4 h-4 text-emerald-400" aria-hidden="true" />
              <span>Privilege Firewall & Permission Evaluator</span>
            </h2>
            <p className="text-xs text-slate-400 mt-1">
              Test live server-side resolution across multi-rank inheritance, explicit deny overrides, server scopes, and strict player/staff authority separation.
            </p>
          </div>
        </div>

        <form onSubmit={handleEvaluate} className="grid grid-cols-1 md:grid-cols-4 gap-3">
          <div>
            <label htmlFor="eval-user" className="block text-xs font-medium text-slate-300 mb-1">
              Target Operator
            </label>
            <input
              id="eval-user"
              list="known-operators"
              value={evalUsername}
              onChange={(e) => setEvalUsername(e.target.value)}
              placeholder="Operator callsign"
              required
              className="w-full px-3 py-2 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs text-slate-100 focus:outline-none focus:ring-2 focus:ring-emerald-500"
            />
            <datalist id="known-operators">
              {players.map((p) => (
                <option key={p.card.account_id} value={p.card.username} />
              ))}
            </datalist>
          </div>

          <div>
            <label htmlFor="eval-node" className="block text-xs font-medium text-slate-300 mb-1">
              Permission Node
            </label>
            <input
              id="eval-node"
              list="common-perm-nodes"
              value={evalNode}
              onChange={(e) => setEvalNode(e.target.value)}
              placeholder="e.g. mod.ban.perm"
              required
              className="w-full px-3 py-2 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs font-mono text-slate-100 focus:outline-none focus:ring-2 focus:ring-emerald-500"
            />
            <datalist id="common-perm-nodes">
              {COMMON_PERMISSION_NODES.map((n) => (
                <option key={n} value={n} />
              ))}
            </datalist>
          </div>

          <div>
            <label htmlFor="eval-server" className="block text-xs font-medium text-slate-300 mb-1">
              Evaluation Shard Scope
            </label>
            <input
              id="eval-server"
              list="known-shards"
              value={evalServerId}
              onChange={(e) => setEvalServerId(e.target.value)}
              placeholder="sector-01-alpha"
              className="w-full px-3 py-2 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs font-mono text-slate-100 focus:outline-none focus:ring-2 focus:ring-emerald-500"
            />
            <datalist id="known-shards">
              <option value="sector-01-alpha" />
              <option value="sector-02-beta" />
              {servers.map((s) => (
                <option key={s.server_id} value={s.server_id} />
              ))}
            </datalist>
          </div>

          <div className="flex items-end">
            <button
              type="submit"
              disabled={evaluating || !token}
              className="w-full px-4 py-2 bg-emerald-600 hover:bg-emerald-500 disabled:opacity-50 text-slate-950 font-semibold text-xs rounded-lg transition-colors whitespace-nowrap"
            >
              {evaluating ? 'Evaluating...' : 'Evaluate Effective Access'}
            </button>
          </div>
        </form>

        {evalError && (
          <div className="mt-3 p-3 bg-red-950/50 border border-red-900/70 rounded-lg text-xs text-red-200">
            {evalError}
          </div>
        )}

        {evalResult && (
          <div className="mt-4 p-4 bg-[#0B0F17] border border-slate-800 rounded-lg flex flex-wrap items-center justify-between gap-4">
            <div className="flex items-center gap-3">
              {evalResult.allowed ? (
                <CheckCircle2 className="w-5 h-5 text-emerald-400 shrink-0" aria-hidden="true" />
              ) : (
                <XCircle className="w-5 h-5 text-red-400 shrink-0" aria-hidden="true" />
              )}
              <div>
                <div className="text-sm font-semibold text-slate-100">
                  {evalResult.allowed ? 'ACCESS GRANTED' : 'ACCESS DENIED'} —{' '}
                  <span className="font-mono">{evalResult.permission_node}</span>
                </div>
                <div className="text-xs text-slate-400 mt-0.5 font-mono">
                  operator={evalResult.username} | shard={evalResult.server_id} | staff_restricted=
                  {String(evalResult.staff_restricted)}
                </div>
              </div>
            </div>
            <div className="text-xs font-mono text-slate-300">
              Active Expanded Ranks:{' '}
              {evalResult.active_ranks.length > 0 ? evalResult.active_ranks.join(', ') : 'None'}
            </div>
          </div>
        )}
      </div>

      {/* Player Identity vs Staff Authority Tiers */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-6">
        <div className="bg-[#111827] border border-slate-800 rounded-xl p-5">
          <div className="mb-4">
            <h3 className="text-sm font-semibold text-slate-100 flex items-center gap-2">
              <Shield className="w-4 h-4 text-sky-400" aria-hidden="true" />
              <span>Player Identity Ranks</span>
            </h3>
            <p className="text-xs text-slate-400 mt-0.5">
              Progression, veteran prestige, and supporter roles. Cannot acquire staff moderation or admin permissions.
            </p>
          </div>
          <div className="grid grid-cols-1 gap-3">
            {playerRanks.map((r) => (
              <RankCard key={r.id} rank={r} />
            ))}
          </div>
        </div>

        <div className="bg-[#111827] border border-slate-800 rounded-xl p-5">
          <div className="mb-4">
            <h3 className="text-sm font-semibold text-slate-100 flex items-center gap-2">
              <Lock className="w-4 h-4 text-amber-400" aria-hidden="true" />
              <span>Staff Authority Roles</span>
            </h3>
            <p className="text-xs text-slate-400 mt-0.5">
              Isolated administrative hierarchy enforced by the Privilege Firewall with priority gating on grants and revocations.
            </p>
          </div>
          <div className="grid grid-cols-1 gap-3">
            {staffRanks.map((r) => (
              <RankCard key={r.id} rank={r} />
            ))}
          </div>
        </div>
      </div>

      {/* Rank Synergies */}
      <div className="bg-[#111827] border border-slate-800 rounded-xl p-5">
        <h3 className="text-sm font-semibold text-slate-100 flex items-center gap-2 mb-3">
          <Sparkles className="w-4 h-4 text-amber-400" aria-hidden="true" />
          <span>Multi-Rank Synergies</span>
        </h3>
        <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
          {(catalog?.synergies ?? []).map((syn) => (
            <div key={syn.id} className="bg-[#0B0F17] border border-slate-800 rounded-lg p-4">
              <div className="flex items-center justify-between gap-2">
                <span
                  className="text-xs font-mono font-semibold"
                  style={{ color: syn.color_hex }}
                >
                  {syn.short_tag}
                </span>
                <span className="text-[11px] font-mono text-slate-500">
                  {syn.cosmetic_loadout_tag}
                </span>
              </div>
              <div className="text-sm font-semibold text-slate-100 mt-1">{syn.display_name}</div>
              <p className="text-xs text-slate-400 mt-1">{syn.description}</p>
              <div className="mt-3 pt-2 border-t border-slate-800 text-[11px] font-mono text-slate-300">
                Requires: {syn.required_ranks.join(' + ')}
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
