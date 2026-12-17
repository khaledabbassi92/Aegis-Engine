import React, { useState } from 'react';
import { FlaskConical, Play, RotateCw, Server, Terminal } from 'lucide-react';
import {
  dispatchServerCommand,
  restartRustProcess,
  runHeadlessDemo,
} from '../api/client';
import type {
  CommandAuditRecord,
  DemoRunResponse,
  PlatformStatusResponse,
} from '../types/aegis';

interface CommandAndVerifyPanelProps {
  token: string | null;
  platformStatus: PlatformStatusResponse | null;
  audits: CommandAuditRecord[];
  onRefresh: () => void;
}

const PRESET_COMMANDS = [
  '/help',
  '/who',
  '/server info',
  '/server list',
  '/rank list',
  '/wave status',
];

export function CommandAndVerifyPanel({
  token,
  platformStatus,
  audits,
  onRefresh,
}: CommandAndVerifyPanelProps) {
  const [commandInput, setCommandInput] = useState('/server info');
  const [consoleHistory, setConsoleHistory] = useState<
    { id: string; cmd: string; ok: boolean; lines: string[] }[]
  >([]);
  const [runningCmd, setRunningCmd] = useState(false);
  const [demoRunning, setDemoRunning] = useState(false);
  const [demoResult, setDemoResult] = useState<DemoRunResponse | null>(null);
  const [restarting, setRestarting] = useState(false);

  async function executeCommand(raw: string) {
    const trimmed = raw.trim();
    if (!trimmed) return;
    if (!token) {
      setConsoleHistory((prev) => [
        {
          id: `${Date.now()}`,
          cmd: trimmed,
          ok: false,
          lines: ['Sign in to execute commands against the Rust CommandEngine.'],
        },
        ...prev,
      ]);
      return;
    }

    setRunningCmd(true);
    try {
      const res = await dispatchServerCommand(token, trimmed);
      setConsoleHistory((prev) => [
        { id: `${Date.now()}`, cmd: trimmed, ok: res.ok, lines: res.lines },
        ...prev,
      ]);
      onRefresh();
    } catch (err) {
      setConsoleHistory((prev) => [
        {
          id: `${Date.now()}`,
          cmd: trimmed,
          ok: false,
          lines: [err instanceof Error ? err.message : 'Command error'],
        },
        ...prev,
      ]);
    } finally {
      setRunningCmd(false);
    }
  }

  async function handleRunDemo() {
    if (!token) return;
    setDemoRunning(true);
    try {
      const res = await runHeadlessDemo(token);
      setDemoResult(res);
    } catch (err) {
      setDemoResult({
        ok: false,
        exit_code: 1,
        output: err instanceof Error ? err.message : 'Failed to run verification suite',
      });
    } finally {
      setDemoRunning(false);
    }
  }

  async function handleRestartRust() {
    if (!token) return;
    setRestarting(true);
    try {
      await restartRustProcess(token);
      window.setTimeout(onRefresh, 1500);
    } finally {
      setRestarting(false);
    }
  }

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6">
        {/* Live Rust Command Console */}
        <div className="xl:col-span-7 bg-[#111827] border border-slate-800 rounded-xl p-5 flex flex-col">
          <div className="flex flex-wrap items-center justify-between gap-2 mb-3">
            <h2 className="text-base font-semibold text-slate-100 flex items-center gap-2">
              <Terminal className="w-4 h-4 text-emerald-400" aria-hidden="true" />
              <span>Authoritative Rust Command Console</span>
            </h2>
            <div className="flex flex-wrap gap-1.5">
              {PRESET_COMMANDS.map((cmd) => (
                <button
                  key={cmd}
                  type="button"
                  onClick={() => {
                    setCommandInput(cmd);
                    void executeCommand(cmd);
                  }}
                  className="px-2 py-1 bg-[#0B0F17] border border-slate-800 hover:border-slate-700 rounded text-[11px] font-mono text-slate-300 whitespace-nowrap shrink-0"
                >
                  {cmd}
                </button>
              ))}
            </div>
          </div>

          <form
            onSubmit={(e) => {
              e.preventDefault();
              void executeCommand(commandInput);
            }}
            className="flex items-center gap-2 mb-4"
          >
            <input
              type="text"
              value={commandInput}
              onChange={(e) => setCommandInput(e.target.value)}
              placeholder="/rank grant ReconOne FIELD-OPERATIVE perm global"
              aria-label="Server command input"
              className="flex-1 px-3 py-2 bg-[#0B0F17] border border-slate-800 rounded-lg text-xs font-mono text-slate-100 placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-emerald-500"
            />
            <button
              type="submit"
              disabled={runningCmd}
              className="flex items-center gap-1.5 px-4 py-2 bg-emerald-600 hover:bg-emerald-500 disabled:opacity-50 text-slate-950 font-semibold text-xs rounded-lg whitespace-nowrap shrink-0"
            >
              <Play className="w-3.5 h-3.5" aria-hidden="true" />
              <span>{runningCmd ? 'Running...' : 'Execute'}</span>
            </button>
          </form>

          <div className="flex-1 bg-[#0B0F17] border border-slate-800 rounded-lg p-3 overflow-y-auto max-h-[320px] min-h-[220px] font-mono text-xs space-y-3">
            {consoleHistory.length === 0 ? (
              <div className="text-slate-500">
                Commands dispatch through the Rust CommandEngine with Privilege Firewall and audit logging enabled.
              </div>
            ) : (
              consoleHistory.map((item) => (
                <div key={item.id} className="space-y-1">
                  <div className="text-slate-400">$ {item.cmd}</div>
                  {item.lines.map((line, idx) => (
                    <div
                      key={idx}
                      className={item.ok ? 'text-emerald-300 pl-2' : 'text-red-300 pl-2'}
                    >
                      {line}
                    </div>
                  ))}
                </div>
              ))
            )}
          </div>
        </div>

        {/* Supervised Rust Process & Logs */}
        <div className="xl:col-span-5 bg-[#111827] border border-slate-800 rounded-xl p-5 flex flex-col">
          <div className="flex items-center justify-between gap-3 mb-3">
            <h3 className="text-base font-semibold text-slate-100 flex items-center gap-2">
              <Server className="w-4 h-4 text-sky-400" aria-hidden="true" />
              <span>Rust Runtime Process</span>
            </h3>
            <button
              type="button"
              disabled={!token || restarting}
              onClick={() => void handleRestartRust()}
              className="flex items-center gap-1.5 px-3 py-1.5 bg-slate-800 hover:bg-slate-700 disabled:opacity-50 text-slate-100 text-xs font-medium rounded-lg whitespace-nowrap shrink-0"
            >
              <RotateCw className="w-3.5 h-3.5" aria-hidden="true" />
              <span>{restarting ? 'Restarting...' : 'Restart Rust'}</span>
            </button>
          </div>

          <div className="grid grid-cols-3 gap-2 mb-3 text-xs font-mono tabular-nums">
            <div className="p-2.5 bg-[#0B0F17] border border-slate-800 rounded-lg">
              <div className="text-slate-400 text-[11px]">Health</div>
              <div
                className={
                  platformStatus?.rust_healthy ? 'text-emerald-400 font-semibold' : 'text-amber-400'
                }
              >
                {platformStatus?.rust_healthy ? 'ONLINE' : 'STARTING'}
              </div>
            </div>
            <div className="p-2.5 bg-[#0B0F17] border border-slate-800 rounded-lg">
              <div className="text-slate-400 text-[11px]">PID</div>
              <div className="text-slate-100">{platformStatus?.rust_pid ?? '—'}</div>
            </div>
            <div className="p-2.5 bg-[#0B0F17] border border-slate-800 rounded-lg">
              <div className="text-slate-400 text-[11px]">Uptime</div>
              <div className="text-slate-100">{platformStatus?.uptime_secs ?? 0}s</div>
            </div>
          </div>

          <div className="flex-1 bg-[#0B0F17] border border-slate-800 rounded-lg p-3 overflow-y-auto max-h-[260px] min-h-[180px] font-mono text-[11px] text-slate-300 space-y-1">
            {(platformStatus?.logs ?? []).slice(-35).map((line, i) => (
              <div key={i} className="break-all">
                {line}
              </div>
            ))}
          </div>
        </div>
      </div>

      {/* Headless Verification Runner (`zs-server demo`) */}
      <div className="bg-[#111827] border border-slate-800 rounded-xl p-5">
        <div className="flex flex-wrap items-center justify-between gap-4 mb-3">
          <div>
            <h3 className="text-base font-semibold text-slate-100 flex items-center gap-2">
              <FlaskConical className="w-4 h-4 text-amber-400" aria-hidden="true" />
              <span>Headless Gameplay & Permission Verification Suite</span>
            </h3>
            <p className="text-xs text-slate-400 mt-0.5">
              Executes the compiled Rust <code className="font-mono text-slate-300">zs-server demo</code> binary to verify rank inheritance, synergies, Privilege Firewall isolation, Hive-Mind mutations, and persistence.
            </p>
          </div>
          <button
            type="button"
            disabled={!token || demoRunning}
            onClick={() => void handleRunDemo()}
            className="flex items-center gap-1.5 px-4 py-2 bg-amber-500 hover:bg-amber-400 disabled:opacity-50 text-slate-950 font-semibold text-xs rounded-lg transition-colors whitespace-nowrap shrink-0"
          >
            <FlaskConical className="w-3.5 h-3.5" aria-hidden="true" />
            <span>{demoRunning ? 'Running Verification...' : 'Run Verification Demo'}</span>
          </button>
        </div>

        {demoResult && (
          <div className="mt-3">
            <div className="flex items-center justify-between text-xs font-mono mb-2">
              <span className={demoResult.ok ? 'text-emerald-400' : 'text-red-400'}>
                {demoResult.ok ? 'VERIFICATION PASSED' : 'VERIFICATION FAILED'} (exit{' '}
                {demoResult.exit_code})
              </span>
            </div>
            <pre className="p-3 bg-[#0B0F17] border border-slate-800 rounded-lg font-mono text-[11px] text-slate-300 overflow-x-auto max-h-[300px]">
              {demoResult.output}
            </pre>
          </div>
        )}
      </div>

      {/* Persistent Command Audit Table */}
      <div className="bg-[#111827] border border-slate-800 rounded-xl p-5">
        <h3 className="text-sm font-semibold text-slate-100 mb-3">
          Recent Command Audit Trail
        </h3>
        {!token ? (
          <div className="text-xs text-slate-400">
            Sign in to view audited administrative commands from the persistent store.
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left border-collapse text-xs">
              <thead>
                <tr className="border-b border-slate-800 text-slate-400">
                  <th className="py-2 pr-3">Actor</th>
                  <th className="py-2 px-3">Command</th>
                  <th className="py-2 px-3">Result</th>
                  <th className="py-2 pl-3 text-right">Time</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-800/70 font-mono text-[11px]">
                {audits.map((a) => (
                  <tr key={a.id}>
                    <td className="py-2 pr-3 text-slate-200">{a.actor_label}</td>
                    <td className="py-2 px-3 text-slate-300">{a.raw_command}</td>
                    <td
                      className={`py-2 px-3 ${
                        a.succeeded ? 'text-emerald-400' : 'text-red-400'
                      }`}
                    >
                      {a.outcome_summary}
                    </td>
                    <td className="py-2 pl-3 text-right text-slate-500 tabular-nums">
                      {new Date(a.created_at).toLocaleTimeString([], { hour12: false })}
                    </td>
                  </tr>
                ))}
                {audits.length === 0 && (
                  <tr>
                    <td colSpan={4} className="py-4 text-center text-slate-500">
                      No command audit records logged yet.
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </div>
  );
}
