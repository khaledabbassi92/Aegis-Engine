import React, { useCallback, useEffect, useState } from 'react';
import {
  Activity,
  Cpu,
  Crosshair,
  Layers,
  LogIn,
  LogOut,
  Shield,
  Terminal,
  Users,
} from 'lucide-react';
import {
  fetchAdminOverview,
  fetchBootstrapStatus,
  fetchCatalog,
  fetchCurrentOperator,
  fetchPlatformStatus,
  fetchWorldState,
} from './api/client';
import { AuthGatePanel } from './components/AuthGatePanel';
import { AuthorityMatrix } from './components/AuthorityMatrix';
import { CommandAndVerifyPanel } from './components/CommandAndVerifyPanel';
import { OperativesPanel } from './components/OperativesPanel';
import { TacticalRadar } from './components/TacticalRadar';
import type {
  AdminOverviewResponse,
  AuthResponse,
  BootstrapStatusResponse,
  CatalogResponse,
  MeResponse,
  PlatformStatusResponse,
  WorldStateResponse,
} from './types/aegis';

type ActiveTab = 'overview' | 'arena' | 'authority' | 'operatives' | 'console';

const NAV_ITEMS: { id: ActiveTab; label: string; icon: React.ComponentType<{ className?: string }> }[] = [
  { id: 'overview', label: 'Overview', icon: Activity },
  { id: 'arena', label: 'Arena', icon: Crosshair },
  { id: 'authority', label: 'Authority', icon: Shield },
  { id: 'operatives', label: 'Operatives', icon: Users },
  { id: 'console', label: 'Console', icon: Terminal },
];

export default function App() {
  const [activeTab, setActiveTab] = useState<ActiveTab>('overview');
  // Security rule: keep Bearer session token strictly in React memory
  const [token, setToken] = useState<string | null>(null);
  const [operator, setOperator] = useState<MeResponse | null>(null);
  const [showAuthDialog, setShowAuthDialog] = useState(false);

  const [bootstrapStatus, setBootstrapStatus] = useState<BootstrapStatusResponse | null>(null);
  const [catalog, setCatalog] = useState<CatalogResponse | null>(null);
  const [world, setWorld] = useState<WorldStateResponse | null>(null);
  const [platformStatus, setPlatformStatus] = useState<PlatformStatusResponse | null>(null);
  const [adminOverview, setAdminOverview] = useState<AdminOverviewResponse | null>(null);
  const [imageFailed, setImageFailed] = useState(false);
  const [bootError, setBootError] = useState<string | null>(null);

  const loadPublicTelemetry = useCallback(async () => {
    try {
      const [plat, bs, w] = await Promise.all([
        fetchPlatformStatus(token ?? undefined),
        fetchBootstrapStatus().catch(() => null),
        fetchWorldState().catch(() => null),
      ]);
      setPlatformStatus(plat);
      if (bs) setBootstrapStatus(bs);
      if (w) {
        setWorld(w);
        setBootError(null);
      }
    } catch (err) {
      setBootError(err instanceof Error ? err.message : 'Waiting for Rust server...');
    }
  }, [token]);

  const loadCatalogOnce = useCallback(async () => {
    try {
      const cat = await fetchCatalog();
      setCatalog(cat);
    } catch {
      // retry on next poll if Rust is still starting
    }
  }, []);

  const loadPrivateOverview = useCallback(async (activeToken: string) => {
    try {
      const me = await fetchCurrentOperator(activeToken);
      setOperator(me);

      // A web account is not an in-game staff role. Only staff accounts load admin data.
      if (!me.is_staff) {
        setAdminOverview(null);
        return;
      }

      try {
        const admin = await fetchAdminOverview(activeToken);
        setAdminOverview(admin);
      } catch {
        // A valid staff session can still lack the specific admin-inspection permission.
        setAdminOverview(null);
      }
    } catch {
      // Clear stale identity and authority data when the session is invalidated.
      setOperator(null);
      setAdminOverview(null);
    }
  }, []);

  useEffect(() => {
    void loadPublicTelemetry();
    void loadCatalogOnce();
    const timer = window.setInterval(() => {
      void loadPublicTelemetry();
    }, 3000);
    return () => window.clearInterval(timer);
  }, [loadPublicTelemetry, loadCatalogOnce]);

  useEffect(() => {
    if (!catalog && platformStatus?.rust_healthy) {
      void loadCatalogOnce();
    }
  }, [catalog, platformStatus?.rust_healthy, loadCatalogOnce]);

  useEffect(() => {
    if (token) {
      void loadPrivateOverview(token);
    } else {
      setOperator(null);
      setAdminOverview(null);
    }
  }, [token, loadPrivateOverview]);

  function handleAuthenticated(auth: AuthResponse) {
    setToken(auth.token);
    setShowAuthDialog(false);
    void fetchBootstrapStatus().then(setBootstrapStatus).catch(() => null);
    void loadPrivateOverview(auth.token);
  }

  function handleSignOut() {
    setToken(null);
    setOperator(null);
    setAdminOverview(null);
    setActiveTab('overview');
  }

  function handleRefreshAll() {
    void loadPublicTelemetry();
    if (token) {
      void loadPrivateOverview(token);
    }
  }

  const needsBootstrap = bootstrapStatus ? !bootstrapStatus.has_overseer : false;
  const visibleNavItems = NAV_ITEMS.filter(
    (item) =>
      !(['authority', 'operatives', 'console'] as ActiveTab[]).includes(item.id) ||
      operator?.is_staff === true,
  );
  const snap = world?.snapshot;
  const hive = world?.hive_telemetry;

  return (
    <div className="min-h-screen bg-[#0B0F17] text-slate-100 flex flex-col">
      {/* 3-Zone Top Bar */}
      <header className="sticky top-0 z-30 bg-[#0B0F17]/95 backdrop-blur border-b border-slate-800">
        <div className="max-w-[1440px] mx-auto px-4 sm:px-6 h-16 flex items-center justify-between gap-4">
          {/* Left: Brand Wordmark */}
          <div className="flex items-center gap-3 min-w-0">
            <div className="w-8 h-8 rounded-lg bg-emerald-600/15 border border-emerald-500/40 flex items-center justify-center text-emerald-400 shrink-0">
              <Cpu className="w-4 h-4" aria-hidden="true" />
            </div>
            <div className="min-w-0">
              <div className="text-sm font-semibold text-slate-100 tracking-tight truncate">
                Aegis Quarantine
              </div>
              <div className="text-[11px] font-mono text-slate-400 truncate">
                {world?.server_id ?? 'sector-01-alpha'}
              </div>
            </div>
          </div>

          {/* Center: Single-line Navigation */}
          <nav aria-label="Primary navigation" className="flex items-center gap-1 overflow-x-auto">
            {visibleNavItems.map((item) => {
              const Icon = item.icon;
              const active = activeTab === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setActiveTab(item.id)}
                  className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium transition-colors whitespace-nowrap shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-emerald-500 ${
                    active
                      ? 'bg-slate-800 text-slate-100'
                      : 'text-slate-400 hover:text-slate-200 hover:bg-slate-800/40'
                  }`}
                >
                  <Icon className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>{item.label}</span>
                </button>
              );
            })}
          </nav>

          {/* Right: 1 Primary CTA */}
          <div className="flex items-center gap-3 shrink-0">
            {operator && (
              <span className="hidden md:inline text-xs font-mono text-slate-300 whitespace-nowrap">
                {operator.card.username} (LVL {operator.card.progression.stats.level})
              </span>
            )}
            {token ? (
              <button
                type="button"
                onClick={handleSignOut}
                className="flex items-center gap-1.5 px-3.5 py-1.5 bg-slate-800 hover:bg-slate-700 text-slate-100 text-xs font-medium rounded-lg transition-colors whitespace-nowrap shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-emerald-500"
              >
                <LogOut className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Sign Out</span>
              </button>
            ) : (
              <button
                type="button"
                onClick={() => setShowAuthDialog(true)}
                className="flex items-center gap-1.5 px-3.5 py-1.5 bg-emerald-600 hover:bg-emerald-500 text-slate-950 text-xs font-semibold rounded-lg transition-colors whitespace-nowrap shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-emerald-400"
              >
                <LogIn className="w-3.5 h-3.5" aria-hidden="true" />
                <span>{needsBootstrap ? 'Claim Overseer' : 'Sign In'}</span>
              </button>
            )}
          </div>
        </div>
      </header>

      {/* Main Content */}
      <main className="flex-1 max-w-[1440px] w-full mx-auto px-4 sm:px-6 py-6 space-y-6">
        {bootError && !world && (
          <div className="p-4 bg-[#111827] border border-amber-800/60 rounded-xl text-xs text-amber-200">
            Starting authoritative Rust server (`zs-server`)... {bootError}
          </div>
        )}

        {token && operator && !operator.is_staff && activeTab === 'overview' && (
          <div className="p-4 bg-[#111827] border border-slate-800 rounded-xl text-xs text-slate-300">
            Console account authenticated. This account has no active in-game staff authority.
            Account registration and website access do not grant ZServer staff permissions.
          </div>
        )}

        {activeTab === 'overview' && (
          <div className="space-y-6">
            {/* Hero Containment Schematic Banner */}
            <section className="relative bg-[#111827] border border-slate-800 rounded-xl overflow-hidden">
              {!imageFailed && (
                <img
                  src="/src/assets/images/sector_telemetry_backdrop_1797542634977.jpg"
                  alt="Subterranean bio-containment sector isometric schematic"
                  referrerPolicy="no-referrer"
                  onError={() => setImageFailed(true)}
                  className="absolute inset-0 w-full h-full object-cover opacity-30 pointer-events-none"
                />
              )}
              <div
                className="absolute inset-0 bg-gradient-to-r from-[#0B0F17] via-[#0B0F17]/85 to-[#0B0F17]/45 pointer-events-none"
                aria-hidden="true"
              />

              <div className="relative z-10 p-6 sm:p-8 flex flex-col lg:flex-row lg:items-center justify-between gap-6">
                <div className="max-w-2xl">
                  <div className="text-xs font-mono text-emerald-400 mb-2">
                    {world?.display_name ?? 'AEGIS QUARANTINE // SECTOR-01'} ·{' '}
                    {world?.map_name ?? 'Sublevel-04 Containment Ring'}
                  </div>
                  <h1 className="text-2xl sm:text-3xl font-semibold text-slate-100 tracking-tight">
                    Authoritative Rust Zombie Command & Authority Console
                  </h1>
                  <p className="text-sm text-slate-300 mt-2">
                    Real-time WebSocket simulation telemetry, adaptive Hive-Mind mutation tracking, and Privilege Firewall administration backed directly by the compiled Rust server.
                  </p>

                  <div className="mt-5 flex flex-wrap items-center gap-3">
                    <button
                      type="button"
                      onClick={() => setActiveTab('arena')}
                      className="flex items-center gap-2 px-4 py-2 bg-emerald-600 hover:bg-emerald-500 text-slate-950 font-semibold text-xs rounded-lg transition-colors whitespace-nowrap"
                    >
                      <Crosshair className="w-4 h-4" aria-hidden="true" />
                      <span>Open Live Tactical Arena</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => setActiveTab('authority')}
                      className="flex items-center gap-2 px-4 py-2 bg-slate-800/90 hover:bg-slate-700 text-slate-100 font-medium text-xs rounded-lg border border-slate-700 transition-colors whitespace-nowrap"
                    >
                      <Shield className="w-4 h-4" aria-hidden="true" />
                      <span>Inspect Rank Matrix</span>
                    </button>
                  </div>
                </div>

                <div className="grid grid-cols-2 gap-3 shrink-0 font-mono text-xs tabular-nums">
                  <div className="px-4 py-3 bg-[#0B0F17]/90 border border-slate-800 rounded-lg">
                    <div className="text-slate-400 text-[11px]">Tick Rate</div>
                    <div className="text-base font-semibold text-slate-100 mt-0.5">
                      {world?.tick_rate_hz ?? 20} Hz
                    </div>
                  </div>
                  <div className="px-4 py-3 bg-[#0B0F17]/90 border border-slate-800 rounded-lg">
                    <div className="text-slate-400 text-[11px]">XP Multiplier</div>
                    <div className="text-base font-semibold text-emerald-400 mt-0.5">
                      {(world?.global_xp_multiplier ?? 1).toFixed(2)}x
                    </div>
                  </div>
                  <div className="px-4 py-3 bg-[#0B0F17]/90 border border-slate-800 rounded-lg">
                    <div className="text-slate-400 text-[11px]">Difficulty</div>
                    <div className="text-sm font-semibold text-slate-100 mt-0.5 uppercase">
                      {snap?.difficulty ?? 'hazard'}
                    </div>
                  </div>
                  <div className="px-4 py-3 bg-[#0B0F17]/90 border border-slate-800 rounded-lg">
                    <div className="text-slate-400 text-[11px]">Rust Engine</div>
                    <div
                      className={`text-sm font-semibold mt-0.5 ${
                        platformStatus?.rust_healthy ? 'text-emerald-400' : 'text-amber-400'
                      }`}
                    >
                      {platformStatus?.rust_healthy ? 'ONLINE' : 'BOOTING'}
                    </div>
                  </div>
                </div>
              </div>
            </section>

            {/* 4-Column Telemetry Strip */}
            <section className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">
              <div className="bg-[#111827] border border-slate-800 rounded-xl p-4">
                <div className="text-xs text-slate-400">Wave & Phase</div>
                <div className="text-2xl font-semibold font-mono tabular-nums text-slate-100 mt-1">
                  Wave {snap?.wave_number ?? 0}
                </div>
                <div className="text-xs font-mono text-emerald-400 mt-1 uppercase">
                  {snap?.phase ?? 'lobby'}
                </div>
              </div>

              <div className="bg-[#111827] border border-slate-800 rounded-xl p-4">
                <div className="text-xs text-slate-400">Active Infected</div>
                <div className="text-2xl font-semibold font-mono tabular-nums text-slate-100 mt-1">
                  {snap?.alive_zombies ?? 0}
                </div>
                <div className="text-xs font-mono text-slate-400 mt-1 tabular-nums">
                  Pending Queue: {snap?.pending_spawns ?? 0}
                </div>
              </div>

              <div className="bg-[#111827] border border-slate-800 rounded-xl p-4">
                <div className="text-xs text-slate-400">Connected Operators</div>
                <div className="text-2xl font-semibold font-mono tabular-nums text-slate-100 mt-1">
                  {snap?.players.length ?? 0} / {world?.max_players ?? 16}
                </div>
                <div className="text-xs font-mono text-slate-400 mt-1 tabular-nums">
                  Alive: {snap?.alive_players ?? 0}
                </div>
              </div>

              <div className="bg-[#111827] border border-slate-800 rounded-xl p-4">
                <div className="text-xs text-slate-400">Hive Camping Index</div>
                <div className="text-2xl font-semibold font-mono tabular-nums text-slate-100 mt-1">
                  {Math.round((hive?.camping_index ?? 0) * 100)}%
                </div>
                <div className="text-xs font-mono text-amber-400 mt-1">
                  Mutations: {snap?.active_mutations.length ?? 0}
                </div>
              </div>
            </section>

            {/* Onboarding / Threat Catalog Grid */}
            <section className="grid grid-cols-1 lg:grid-cols-12 gap-6">
              {!token && (
                <div className="lg:col-span-5">
                  <AuthGatePanel
                    bootstrapStatus={bootstrapStatus}
                    onAuthenticated={handleAuthenticated}
                  />
                </div>
              )}

              <div className={token ? 'lg:col-span-12' : 'lg:col-span-7'}>
                <div className="bg-[#111827] border border-slate-800 rounded-xl p-5 h-full">
                  <div className="flex items-center justify-between mb-4">
                    <h2 className="text-base font-semibold text-slate-100 flex items-center gap-2">
                      <Layers className="w-4 h-4 text-emerald-400" aria-hidden="true" />
                      <span>Configured Infected Archetypes</span>
                    </h2>
                    <span className="text-xs font-mono text-slate-400 tabular-nums">
                      {(catalog?.zombies ?? []).length} Classes
                    </span>
                  </div>

                  <div className="overflow-x-auto">
                    <table className="w-full text-left border-collapse text-xs">
                      <thead>
                        <tr className="border-b border-slate-800 text-slate-400">
                          <th className="py-2 pr-3">Codename</th>
                          <th className="py-2 px-3">Role</th>
                          <th className="py-2 px-3 text-right">Base HP</th>
                          <th className="py-2 px-3 text-right">Speed</th>
                          <th className="py-2 px-3 text-right">Min Wave</th>
                          <th className="py-2 pl-3 text-right">XP Reward</th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-slate-800/70 font-mono tabular-nums">
                        {(catalog?.zombies ?? []).map((z) => (
                          <tr key={z.id}>
                            <td className="py-2.5 pr-3 font-sans font-semibold text-slate-100">
                              {z.codename}
                            </td>
                            <td className="py-2.5 px-3 text-slate-300 uppercase text-[11px]">
                              {z.role}
                            </td>
                            <td className="py-2.5 px-3 text-right text-slate-200">{z.base_hp}</td>
                            <td className="py-2.5 px-3 text-right text-slate-300">
                              {z.move_speed.toFixed(1)}
                            </td>
                            <td className="py-2.5 px-3 text-right text-slate-300">
                              W{z.min_wave}
                            </td>
                            <td className="py-2.5 pl-3 text-right text-emerald-400">
                              +{z.xp_reward}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                </div>
              </div>
            </section>
          </div>
        )}

        {activeTab === 'arena' && (
          <TacticalRadar
            world={world}
            catalog={catalog}
            token={token}
            operator={operator}
            onRefreshWorld={handleRefreshAll}
          />
        )}

        {activeTab === 'authority' && (
          <AuthorityMatrix
            catalog={catalog}
            players={adminOverview?.players ?? []}
            servers={adminOverview?.servers ?? []}
            token={token}
            defaultUsername={operator?.card.username ?? ''}
          />
        )}

        {activeTab === 'operatives' && (
          <OperativesPanel
            players={adminOverview?.players ?? []}
            catalog={catalog}
            token={token}
            onRefresh={handleRefreshAll}
          />
        )}

        {activeTab === 'console' && (
          <CommandAndVerifyPanel
            token={token}
            platformStatus={platformStatus}
            audits={adminOverview?.command_audits ?? []}
            onRefresh={handleRefreshAll}
          />
        )}
      </main>

      {/* Sign-In Dialog Modal */}
      {showAuthDialog && !token && (
        <div
          className="fixed inset-0 z-50 bg-black/75 backdrop-blur-sm flex items-center justify-center p-4"
          role="dialog"
          aria-modal="true"
        >
          <AuthGatePanel
            bootstrapStatus={bootstrapStatus}
            onAuthenticated={handleAuthenticated}
            onClose={() => setShowAuthDialog(false)}
          />
        </div>
      )}
    </div>
  );
}
