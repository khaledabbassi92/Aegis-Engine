import React, { useEffect, useMemo, useRef, useState } from 'react';
import { Crosshair, Flame, Navigation, Radio, ShieldAlert, Skull, Swords, Zap } from 'lucide-react';
import { buildWsUrl, dispatchServerCommand } from '../api/client';
import type {
  CatalogResponse,
  CommandOutput,
  MeResponse,
  PlayerEntityState,
  Vec3,
  WeaponDefinition,
  WorldSnapshot,
  WorldStateResponse,
  ZombieEntityState,
} from '../types/aegis';

interface TacticalRadarProps {
  world: WorldStateResponse | null;
  catalog: CatalogResponse | null;
  token: string | null;
  operator: MeResponse | null;
  onRefreshWorld: () => void;
}

interface CombatLogEntry {
  id: string;
  ts: string;
  kind: 'hit' | 'kill' | 'hive' | 'announce' | 'command' | 'error';
  text: string;
}

const ARENA_EXTENT = 42;
const SVG_SIZE = 600;
const SVG_HALF = SVG_SIZE / 2;

function toSvgCoords(pos: Vec3, center: Vec3): { x: number; y: number } {
  const scale = SVG_HALF / ARENA_EXTENT;
  return {
    x: SVG_HALF + (pos.x - center.x) * scale,
    y: SVG_HALF + (pos.z - center.z) * scale,
  };
}

function toWorldCoords(svgX: number, svgY: number, center: Vec3): Vec3 {
  const scale = ARENA_EXTENT / SVG_HALF;
  return {
    x: Number((center.x + (svgX - SVG_HALF) * scale).toFixed(2)),
    y: 0,
    z: Number((center.z + (svgY - SVG_HALF) * scale).toFixed(2)),
  };
}

function roleColor(role: ZombieEntityState['role']): string {
  switch (role) {
    case 'swarm':
      return '#f59e0b';
    case 'flanker':
      return '#fb923c';
    case 'vanguard':
      return '#94a3b8';
    case 'artillery':
      return '#a3e635';
    case 'coordinator':
      return '#38bdf8';
    case 'apex_boss':
      return '#ef4444';
  }
}

export function TacticalRadar({
  world,
  catalog,
  token,
  operator,
  onRefreshWorld,
}: TacticalRadarProps) {
  const [wsConnected, setWsConnected] = useState(false);
  const [wsSnapshot, setWsSnapshot] = useState<WorldSnapshot | null>(null);
  const [selectedWeapon, setSelectedWeapon] = useState<string>('MK18_CARBINE');
  const [headshotClaim, setHeadshotClaim] = useState(true);
  const [selectedZombieId, setSelectedZombieId] = useState<number | null>(null);
  const [moveTarget, setMoveTarget] = useState<Vec3 | null>(null);
  const [logs, setLogs] = useState<CombatLogEntry[]>([]);
  const [spawnArchetype, setSpawnArchetype] = useState('SHAMBLER');
  const [spawnCount, setSpawnCount] = useState(3);
  const [difficultyChoice, setDifficultyChoice] = useState('hazard');
  const [directorBusy, setDirectorBusy] = useState(false);

  const wsRef = useRef<WebSocket | null>(null);
  const seqRef = useRef(1);
  const moveTargetRef = useRef<Vec3 | null>(null);
  const activeSnapshot = wsSnapshot ?? world?.snapshot ?? null;

  moveTargetRef.current = moveTarget;

  const pushLog = (kind: CombatLogEntry['kind'], text: string) => {
    const entry: CombatLogEntry = {
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      ts: new Date().toLocaleTimeString([], { hour12: false }),
      kind,
      text,
    };
    setLogs((prev) => [entry, ...prev].slice(0, 40));
  };

  useEffect(() => {
    if (!token) {
      wsRef.current?.close();
      wsRef.current = null;
      setWsConnected(false);
      setWsSnapshot(null);
      return;
    }

    const ws = new WebSocket(buildWsUrl());
    wsRef.current = ws;

    ws.onopen = () => {
      ws.send(
        JSON.stringify({
          type: 'authenticate',
          token,
          client_version: 1,
        }),
      );
    };

    ws.onmessage = (ev) => {
      try {
        const msg = JSON.parse(String(ev.data)) as { type: string; [key: string]: unknown };
        switch (msg.type) {
          case 'authenticated':
            setWsConnected(true);
            pushLog(
              'command',
              `Linked to ${String(msg.server_id)} @ ${String(msg.tick_rate_hz)}Hz${
                msg.resumed_session ? ' (grace session resumed)' : ''
              }`,
            );
            break;
          case 'world_snapshot': {
            const snap = msg as unknown as WorldSnapshot;
            setWsSnapshot(snap);
            break;
          }
          case 'combat_result': {
            const hit = msg.hit as {
              damage_dealt: number;
              headshot: boolean;
              killed: boolean;
              archetype_id: string;
            };
            const xp = msg.xp as { xp_granted?: number } | null;
            pushLog(
              hit.killed ? 'kill' : 'hit',
              `${hit.killed ? 'Eliminated' : 'Hit'} ${hit.archetype_id} for ${hit.damage_dealt.toFixed(
                1,
              )} dmg${hit.headshot ? ' [HS]' : ''}${
                xp?.xp_granted ? ` (+${xp.xp_granted} XP)` : ''
              }`,
            );
            break;
          }
          case 'hive_alert': {
            const warnings = (msg.warnings as string[]) || [];
            const eventName = msg.event ? ` | Event: ${String(msg.event)}` : '';
            pushLog(
              'hive',
              `Wave #${String(msg.wave)}${eventName}${
                warnings.length > 0 ? ` — ${warnings.join(' ')}` : ''
              }`,
            );
            break;
          }
          case 'announcement':
            pushLog('announce', `[${String(msg.actor)}] ${String(msg.message)}`);
            break;
          case 'command_result': {
            const out = msg as unknown as CommandOutput;
            pushLog(out.ok ? 'command' : 'error', out.lines.join(' | '));
            break;
          }
          case 'error':
            pushLog('error', String(msg.message ?? 'Server error'));
            break;
          case 'kicked':
            pushLog('error', `Disconnected: ${String(msg.reason ?? 'kicked')}`);
            setWsConnected(false);
            break;
        }
      } catch {
        // ignore non-json frames
      }
    };

    ws.onclose = () => {
      setWsConnected(false);
      wsRef.current = null;
    };

    return () => {
      ws.close();
      wsRef.current = null;
      setWsConnected(false);
    };
  }, [token]);

  const selfPlayer: PlayerEntityState | null = useMemo(() => {
    if (!activeSnapshot || !operator) return null;
    return (
      activeSnapshot.players.find((p) => p.account_id === operator.card.account_id) ?? null
    );
  }, [activeSnapshot, operator]);

  const selfPosRef = useRef<Vec3>({ x: 0, y: 0, z: 0 });
  if (selfPlayer) {
    selfPosRef.current = selfPlayer.position;
  }

  // Step movement smoothly <= 8m per frame so Rust anti-teleport guard accepts long radar clicks
  useEffect(() => {
    if (!wsConnected) return;
    const timer = window.setInterval(() => {
      const target = moveTargetRef.current;
      const ws = wsRef.current;
      if (!target || !ws || ws.readyState !== WebSocket.OPEN) return;

      const current = selfPosRef.current;
      const dx = target.x - current.x;
      const dz = target.z - current.z;
      const dist = Math.hypot(dx, dz);
      if (dist < 0.45) {
        setMoveTarget(null);
        return;
      }

      const step = Math.min(dist, 6.5);
      const nextPos: Vec3 = {
        x: Number((current.x + (dx / dist) * step).toFixed(2)),
        y: 0,
        z: Number((current.z + (dz / dist) * step).toFixed(2)),
      };
      const aimDir: Vec3 = {
        x: Number((dx / dist).toFixed(4)),
        y: 0,
        z: Number((dz / dist).toFixed(4)),
      };

      seqRef.current += 1;
      ws.send(
        JSON.stringify({
          type: 'move_intent',
          pos: nextPos,
          aim_dir: aimDir,
          seq: seqRef.current,
        }),
      );
    }, 150);

    return () => window.clearInterval(timer);
  }, [wsConnected]);

  const weapons: WeaponDefinition[] = catalog?.weapons ?? [];
  const activeWeaponDef = useMemo(
    () => weapons.find((w) => w.id === selectedWeapon) ?? weapons[0] ?? null,
    [weapons, selectedWeapon],
  );
  const operatorLevel = operator?.card.progression.stats.level ?? 1;

  const radarCenter: Vec3 = useMemo(() => {
    if (selfPlayer) return selfPlayer.position;
    if (world?.hive_telemetry.squad_centroid) return world.hive_telemetry.squad_centroid;
    return { x: 0, y: 0, z: 0 };
  }, [selfPlayer, world]);

  function handleCanvasClick(e: React.MouseEvent<SVGSVGElement>) {
    if (!wsConnected || !wsRef.current || !selfPlayer) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const svgX = ((e.clientX - rect.left) / rect.width) * SVG_SIZE;
    const svgY = ((e.clientY - rect.top) / rect.height) * SVG_SIZE;
    const dest = toWorldCoords(svgX, svgY, radarCenter);
    setMoveTarget(dest);
  }

  function handleFireAtZombie(e: React.MouseEvent, zombie: ZombieEntityState) {
    e.stopPropagation();
    setSelectedZombieId(zombie.entity_id);
    if (!wsConnected || !wsRef.current || wsRef.current.readyState !== WebSocket.OPEN) {
      pushLog('error', 'Connect to live WebSocket arena first by signing in.');
      return;
    }
    if (!selfPlayer) return;
    const dx = zombie.position.x - selfPlayer.position.x;
    const dz = zombie.position.z - selfPlayer.position.z;
    const len = Math.hypot(dx, dz) || 1;
    seqRef.current += 1;
    const nonce = `${Date.now()}-${seqRef.current}-${Math.random().toString(36).slice(2, 8)}`;

    wsRef.current.send(
      JSON.stringify({
        type: 'fire_intent',
        weapon_id: selectedWeapon,
        aim_dir: { x: dx / len, y: 0, z: dz / len },
        target_entity_id: zombie.entity_id,
        claim_headshot: headshotClaim,
        seq: seqRef.current,
        nonce,
      }),
    );
  }

  async function runDirectorCommand(cmd: string) {
    if (!token) {
      pushLog('error', 'Sign in with staff privileges to control waves or spawns.');
      return;
    }
    setDirectorBusy(true);
    try {
      const out = await dispatchServerCommand(token, cmd);
      pushLog(out.ok ? 'command' : 'error', out.lines.join(' | '));
      onRefreshWorld();
    } catch (err) {
      pushLog('error', err instanceof Error ? err.message : 'Director command failed');
    } finally {
      setDirectorBusy(false);
    }
  }

  const hive = world?.hive_telemetry;
  const damageEntries = Object.entries(hive?.damage_by_type ?? {});
  const totalDamage = hive?.total_damage || 1;
  const weaponRangePx = activeWeaponDef
    ? (activeWeaponDef.max_range * SVG_HALF) / ARENA_EXTENT
    : 0;
  const coordinatorAuraPx = (14.0 * SVG_HALF) / ARENA_EXTENT;

  return (
    <div className="grid grid-cols-1 xl:grid-cols-12 gap-6">
      <div className="xl:col-span-8 bg-[#111827] border border-slate-800 rounded-xl p-5 flex flex-col">
        <div className="flex flex-wrap items-center justify-between gap-3 mb-4">
          <div>
            <h2 className="text-base font-semibold text-slate-100">
              Live Containment Arena Radar
            </h2>
            <p className="text-xs text-slate-400 mt-0.5">
              {wsConnected
                ? 'Click terrain to deploy MoveIntent steps or click an infected contact to fire.'
                : token
                  ? 'Establishing live WebSocket telemetry link...'
                  : 'Spectating public snapshot. Sign in to connect an active operator to the arena.'}
            </p>
          </div>
          <div className="flex items-center gap-4 text-xs font-mono tabular-nums">
            <span className={wsConnected ? 'text-emerald-400' : 'text-amber-400'}>
              {wsConnected ? 'WS LINKED' : 'SPECTATE'}
            </span>
            <span className="text-slate-300">
              TICK {activeSnapshot?.tick ?? 0}
            </span>
            <span className="text-slate-300">
              WAVE {activeSnapshot?.wave_number ?? 0} ({activeSnapshot?.phase ?? 'lobby'})
            </span>
          </div>
        </div>

        <div className="relative bg-[#0B0F17] border border-slate-800 rounded-lg overflow-hidden">
          <svg
            viewBox={`0 0 ${SVG_SIZE} ${SVG_SIZE}`}
            onClick={handleCanvasClick}
            className="w-full max-h-[540px] aspect-square mx-auto block cursor-crosshair select-none"
          >
            <defs>
              <pattern id="radarGrid" width="37.5" height="37.5" patternUnits="userSpaceOnUse">
                <path
                  d="M 37.5 0 L 0 0 0 37.5"
                  fill="none"
                  stroke="#1e293b"
                  strokeWidth="0.75"
                />
              </pattern>
            </defs>
            <rect width={SVG_SIZE} height={SVG_SIZE} fill="url(#radarGrid)" />

            {/* Concentric 15m and 30m range rings */}
            <circle
              cx={SVG_HALF}
              cy={SVG_HALF}
              r={(15 * SVG_HALF) / ARENA_EXTENT}
              fill="none"
              stroke="#1e293b"
              strokeWidth="1"
              strokeDasharray="4 4"
            />
            <circle
              cx={SVG_HALF}
              cy={SVG_HALF}
              r={(30 * SVG_HALF) / ARENA_EXTENT}
              fill="none"
              stroke="#1e293b"
              strokeWidth="1"
              strokeDasharray="4 4"
            />
            <line x1={SVG_HALF} y1={0} x2={SVG_HALF} y2={SVG_SIZE} stroke="#1e293b" strokeWidth="1" />
            <line x1={0} y1={SVG_HALF} x2={SVG_SIZE} y2={SVG_HALF} stroke="#1e293b" strokeWidth="1" />

            {/* Weapon range envelope around self */}
            {selfPlayer && activeWeaponDef && (
              <circle
                cx={toSvgCoords(selfPlayer.position, radarCenter).x}
                cy={toSvgCoords(selfPlayer.position, radarCenter).y}
                r={weaponRangePx}
                fill="rgba(16, 185, 129, 0.04)"
                stroke="rgba(16, 185, 129, 0.28)"
                strokeWidth="1"
                strokeDasharray="6 4"
              />
            )}

            {/* Squad centroid crosshair */}
            {hive?.squad_centroid && (
              <g
                transform={`translate(${toSvgCoords(hive.squad_centroid, radarCenter).x}, ${
                  toSvgCoords(hive.squad_centroid, radarCenter).y
                })`}
              >
                <line x1="-6" y1="0" x2="6" y2="0" stroke="#64748b" strokeWidth="1.2" />
                <line x1="0" y1="-6" x2="0" y2="6" stroke="#64748b" strokeWidth="1.2" />
              </g>
            )}

            {/* Move target waypoint */}
            {moveTarget && (
              <g
                transform={`translate(${toSvgCoords(moveTarget, radarCenter).x}, ${
                  toSvgCoords(moveTarget, radarCenter).y
                })`}
              >
                <circle r="7" fill="none" stroke="#10b981" strokeWidth="1.5" strokeDasharray="3 2" />
                <circle r="2" fill="#10b981" />
              </g>
            )}

            {/* Infected contacts */}
            {(activeSnapshot?.zombies ?? []).map((z) => {
              const pt = toSvgCoords(z.position, radarCenter);
              const col = roleColor(z.role);
              const hpPct = Math.max(0, Math.min(1, z.hp / (z.max_hp || 1)));
              const isSelected = selectedZombieId === z.entity_id;

              return (
                <g
                  key={z.entity_id}
                  transform={`translate(${pt.x}, ${pt.y})`}
                  onClick={(e) => handleFireAtZombie(e, z)}
                  className="cursor-pointer"
                >
                  {z.role === 'coordinator' && (
                    <circle
                      r={coordinatorAuraPx}
                      fill="rgba(56, 189, 248, 0.05)"
                      stroke="rgba(56, 189, 248, 0.35)"
                      strokeWidth="1"
                      strokeDasharray="5 4"
                    />
                  )}
                  {isSelected && (
                    <circle r="13" fill="none" stroke="#f8fafc" strokeWidth="1.2" strokeDasharray="2 2" />
                  )}
                  {z.role === 'apex_boss' ? (
                    <polygon points="0,-10 10,0 0,10 -10,0" fill={col} stroke="#0B0F17" strokeWidth="1.5" />
                  ) : z.role === 'vanguard' ? (
                    <rect x="-6" y="-6" width="12" height="12" fill={col} stroke="#0B0F17" strokeWidth="1.5" />
                  ) : z.role === 'coordinator' ? (
                    <polygon points="0,-8 8,6 -8,6" fill={col} stroke="#0B0F17" strokeWidth="1.5" />
                  ) : (
                    <circle r="5.5" fill={col} stroke={z.rallied ? '#38bdf8' : '#0B0F17'} strokeWidth="1.5" />
                  )}
                  {/* Mini HP bar */}
                  <rect x="-10" y="-14" width="20" height="2.5" fill="#1e293b" rx="1" />
                  <rect x="-10" y="-14" width={20 * hpPct} height="2.5" fill={col} rx="1" />
                  <text
                    y="17"
                    textAnchor="middle"
                    fill="#cbd5e1"
                    fontSize="9"
                    fontFamily="JetBrains Mono, monospace"
                  >
                    {z.archetype_id}
                  </text>
                </g>
              );
            })}

            {/* Operators */}
            {(activeSnapshot?.players ?? []).map((p) => {
              const pt = toSvgCoords(p.position, radarCenter);
              const isSelf = operator?.card.account_id === p.account_id;
              const hpPct = Math.max(0, Math.min(1, p.hp / (p.max_hp || 1)));
              return (
                <g key={p.account_id} transform={`translate(${pt.x}, ${pt.y})`}>
                  <line
                    x1="0"
                    y1="0"
                    x2={p.aim_dir.x * 16}
                    y2={p.aim_dir.z * 16}
                    stroke={isSelf ? '#34d399' : '#60a5fa'}
                    strokeWidth="1.8"
                  />
                  <circle
                    r="7"
                    fill={p.alive ? (isSelf ? '#10b981' : '#3b82f6') : '#64748b'}
                    stroke="#0B0F17"
                    strokeWidth="2"
                  />
                  <rect x="-12" y="-16" width="24" height="3" fill="#1e293b" rx="1" />
                  <rect
                    x="-12"
                    y="-16"
                    width={24 * hpPct}
                    height="3"
                    fill={isSelf ? '#34d399' : '#60a5fa'}
                    rx="1"
                  />
                  <text
                    y="18"
                    textAnchor="middle"
                    fill={isSelf ? '#6ee7b7' : '#e2e8f0'}
                    fontSize="10"
                    fontWeight="600"
                    fontFamily="JetBrains Mono, monospace"
                  >
                    {p.username}
                  </text>
                </g>
              );
            })}
          </svg>
        </div>

        {/* Weapon & Combat Bar */}
        <div className="mt-4 pt-4 border-t border-slate-800 flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2">
            {weapons.map((w) => {
              const unlocked = operatorLevel >= w.unlock_level;
              const selected = selectedWeapon === w.id;
              return (
                <button
                  key={w.id}
                  type="button"
                  disabled={!unlocked}
                  onClick={() => setSelectedWeapon(w.id)}
                  title={`${w.display_name} — ${w.base_damage} DMG / ${w.max_range}m range (Req LVL ${w.unlock_level})`}
                  className={`px-3 py-1.5 rounded-md text-xs font-medium border transition-colors whitespace-nowrap shrink-0 ${
                    selected
                      ? 'bg-emerald-600/20 border-emerald-500 text-emerald-300'
                      : unlocked
                        ? 'bg-[#0B0F17] border-slate-800 text-slate-300 hover:border-slate-700'
                        : 'bg-[#0B0F17] border-slate-800/60 text-slate-600 cursor-not-allowed'
                  }`}
                >
                  <span>{w.display_name}</span>
                  {!unlocked && (
                    <span className="ml-1.5 font-mono text-[10px]">L{w.unlock_level}</span>
                  )}
                </button>
              );
            })}
          </div>

          <button
            type="button"
            onClick={() => setHeadshotClaim((v) => !v)}
            className={`flex items-center gap-1.5 px-3 py-1.5 rounded-md text-xs font-medium border transition-colors whitespace-nowrap shrink-0 ${
              headshotClaim
                ? 'bg-amber-500/15 border-amber-500/50 text-amber-300'
                : 'bg-[#0B0F17] border-slate-800 text-slate-400'
            }`}
          >
            <Crosshair className="w-3.5 h-3.5" aria-hidden="true" />
            <span>{headshotClaim ? 'Precision Aim (Headshot)' : 'Center Mass'}</span>
          </button>
        </div>
      </div>

      {/* Right Column: Hive-Mind Telemetry, Wave Director & Combat Feed */}
      <div className="xl:col-span-4 flex flex-col gap-6">
        <div className="bg-[#111827] border border-slate-800 rounded-xl p-5">
          <div className="flex items-center justify-between mb-3">
            <h3 className="text-sm font-semibold text-slate-100 flex items-center gap-2">
              <Zap className="w-4 h-4 text-amber-400" aria-hidden="true" />
              <span>Hive-Mind Adaptation</span>
            </h3>
            <span className="text-xs font-mono tabular-nums text-slate-400">
              CI {(hive?.camping_index ?? 0).toFixed(2)}
            </span>
          </div>

          <div className="space-y-3 text-xs">
            <div>
              <div className="flex justify-between text-slate-400 mb-1">
                <span>Squad Camping Index</span>
                <span className="font-mono tabular-nums text-slate-200">
                  {Math.round((hive?.camping_index ?? 0) * 100)}%
                </span>
              </div>
              <div className="h-1.5 bg-[#0B0F17] rounded overflow-hidden">
                <div
                  className="h-full bg-amber-500 transition-all"
                  style={{ width: `${Math.min(100, Math.round((hive?.camping_index ?? 0) * 100))}%` }}
                />
              </div>
            </div>

            <div>
              <div className="text-slate-400 mb-1.5">Damage Resistance Telemetry</div>
              {damageEntries.length === 0 ? (
                <div className="text-slate-500 font-mono">No combat telemetry recorded yet.</div>
              ) : (
                <div className="space-y-1.5">
                  {damageEntries.map(([dtype, amount]) => {
                    const pct = Math.round((amount / totalDamage) * 100);
                    return (
                      <div key={dtype}>
                        <div className="flex justify-between font-mono text-[11px] text-slate-300">
                          <span className="uppercase">{dtype}</span>
                          <span className="tabular-nums">
                            {Math.round(amount)} ({pct}%)
                          </span>
                        </div>
                        <div className="h-1 bg-[#0B0F17] rounded overflow-hidden mt-0.5">
                          <div className="h-full bg-emerald-500" style={{ width: `${pct}%` }} />
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>

            <div>
              <div className="text-slate-400 mb-1">Active Hive Mutations</div>
              {(activeSnapshot?.active_mutations ?? []).length === 0 ? (
                <div className="text-slate-500 font-mono">None active on current wave.</div>
              ) : (
                <div className="flex flex-wrap gap-1.5">
                  {activeSnapshot?.active_mutations.map((m) => (
                    <span
                      key={m}
                      className="px-2 py-0.5 bg-red-950/50 border border-red-900/70 rounded text-[11px] font-mono text-red-200"
                    >
                      {m}
                    </span>
                  ))}
                </div>
              )}
            </div>
          </div>
        </div>

        {/* Wave Director Controls */}
        <div className="bg-[#111827] border border-slate-800 rounded-xl p-5">
          <h3 className="text-sm font-semibold text-slate-100 flex items-center gap-2 mb-3">
            <Radio className="w-4 h-4 text-emerald-400" aria-hidden="true" />
            <span>Wave Director</span>
          </h3>

          <div className="space-y-3">
            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={directorBusy}
                onClick={() => void runDirectorCommand('/wave start')}
                className="flex-1 flex items-center justify-center gap-1.5 px-3 py-2 bg-emerald-600 hover:bg-emerald-500 disabled:opacity-50 text-slate-950 text-xs font-semibold rounded-lg transition-colors whitespace-nowrap"
              >
                <Flame className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Force Next Wave</span>
              </button>
              <select
                value={difficultyChoice}
                onChange={(e) => setDifficultyChoice(e.target.value)}
                aria-label="Difficulty preset"
                className="px-2.5 py-2 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs text-slate-200 focus:outline-none focus:ring-2 focus:ring-emerald-500"
              >
                <option value="containment">Containment</option>
                <option value="hazard">Hazard</option>
                <option value="protocol_zero">Protocol Zero</option>
                <option value="extinction">Extinction</option>
              </select>
              <button
                type="button"
                disabled={directorBusy}
                onClick={() => void runDirectorCommand(`/difficulty ${difficultyChoice}`)}
                className="px-3 py-2 bg-slate-800 hover:bg-slate-700 disabled:opacity-50 text-slate-100 text-xs font-medium rounded-lg whitespace-nowrap shrink-0"
              >
                Set
              </button>
            </div>

            <div className="flex items-center gap-2">
              <select
                value={spawnArchetype}
                onChange={(e) => setSpawnArchetype(e.target.value)}
                aria-label="Zombie archetype"
                className="flex-1 px-2.5 py-2 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs text-slate-200 focus:outline-none focus:ring-2 focus:ring-emerald-500"
              >
                {(catalog?.zombies ?? []).map((z) => (
                  <option key={z.id} value={z.id}>
                    {z.codename} ({z.role})
                  </option>
                ))}
              </select>
              <input
                type="number"
                min={1}
                max={25}
                value={spawnCount}
                onChange={(e) => setSpawnCount(Number(e.target.value))}
                aria-label="Spawn count"
                className="w-16 px-2.5 py-2 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs font-mono tabular-nums text-slate-200 focus:outline-none focus:ring-2 focus:ring-emerald-500"
              />
              <button
                type="button"
                disabled={directorBusy}
                onClick={() => void runDirectorCommand(`/zombie spawn ${spawnArchetype} ${spawnCount}`)}
                className="flex items-center gap-1 px-3 py-2 bg-slate-800 hover:bg-slate-700 disabled:opacity-50 text-slate-100 text-xs font-medium rounded-lg whitespace-nowrap shrink-0"
              >
                <Skull className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Spawn</span>
              </button>
            </div>
          </div>
        </div>

        {/* Live Combat & Event Feed */}
        <div className="bg-[#111827] border border-slate-800 rounded-xl p-5 flex-1 flex flex-col min-h-[220px]">
          <div className="flex items-center justify-between mb-3">
            <h3 className="text-sm font-semibold text-slate-100 flex items-center gap-2">
              <Swords className="w-4 h-4 text-slate-300" aria-hidden="true" />
              <span>Tactical Combat Feed</span>
            </h3>
            {selfPlayer && (
              <span className="text-xs font-mono tabular-nums text-emerald-400 flex items-center gap-1">
                <Navigation className="w-3 h-3" aria-hidden="true" />
                ({selfPlayer.position.x.toFixed(1)}, {selfPlayer.position.z.toFixed(1)})
              </span>
            )}
          </div>
          <div className="flex-1 bg-[#0B0F17] border border-slate-800 rounded-lg p-3 overflow-y-auto max-h-[230px] space-y-1.5 font-mono text-[11px]">
            {logs.length === 0 ? (
              <div className="text-slate-500 flex items-center gap-1.5">
                <ShieldAlert className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Awaiting live WebSocket events and weapon discharges.</span>
              </div>
            ) : (
              logs.map((entry) => (
                <div
                  key={entry.id}
                  className={
                    entry.kind === 'error'
                      ? 'text-red-400'
                      : entry.kind === 'kill'
                        ? 'text-emerald-400'
                        : entry.kind === 'hive'
                          ? 'text-amber-300'
                          : entry.kind === 'announce'
                            ? 'text-sky-300'
                            : 'text-slate-300'
                  }
                >
                  <span className="text-slate-500 mr-2">{entry.ts}</span>
                  <span>{entry.text}</span>
                </div>
              ))
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
