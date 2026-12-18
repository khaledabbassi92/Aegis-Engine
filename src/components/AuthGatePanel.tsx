import React, { useState } from 'react';
import { KeyRound, ShieldCheck, UserPlus } from 'lucide-react';
import { bootstrapOverseer, loginOperator, registerOperator } from '../api/client';
import type { AuthResponse, BootstrapStatusResponse } from '../types/aegis';

interface AuthGatePanelProps {
  bootstrapStatus: BootstrapStatusResponse | null;
  onAuthenticated: (auth: AuthResponse) => void;
  onClose?: () => void;
}

export function AuthGatePanel({
  bootstrapStatus,
  onAuthenticated,
  onClose,
}: AuthGatePanelProps) {
  const needsBootstrap = bootstrapStatus
    ? (bootstrapStatus.bootstrap_open ?? !bootstrapStatus.has_overseer)
    : false;
  const [mode, setMode] = useState<'bootstrap' | 'login' | 'register'>(
    needsBootstrap ? 'bootstrap' : 'login',
  );
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const activeMode = needsBootstrap && mode === 'login' ? 'bootstrap' : mode;

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    setError(null);
    setSubmitting(true);
    try {
      let res: AuthResponse;
      if (activeMode === 'bootstrap') {
        res = await bootstrapOverseer(username.trim(), password);
      } else if (activeMode === 'register') {
        res = await registerOperator(username.trim(), password);
      } else {
        res = await loginOperator(username.trim(), password);
      }
      onAuthenticated(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Authentication failed');
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div className="bg-[#111827] border border-slate-800 rounded-xl p-6 max-w-md w-full">
      <div className="flex items-start justify-between gap-4 mb-5">
        <div>
          <h2 className="text-lg font-semibold text-slate-100">
            {activeMode === 'bootstrap'
              ? 'Claim Initial Overseer Account'
              : activeMode === 'register'
                ? 'Register Field Operator'
                : 'Operator Sign In'}
          </h2>
          <p className="text-sm text-slate-400 mt-1">
            {activeMode === 'bootstrap'
              ? 'No Overseer exists on this shard yet. Create the primary administrative account to unlock command execution.'
              : 'Authenticate against the Rust server Argon2id store to manage ranks, waves, and live combat.'}
          </p>
        </div>
        {onClose && (
          <button
            type="button"
            onClick={onClose}
            className="px-2.5 py-1 text-xs font-medium text-slate-400 hover:text-slate-100 rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-emerald-500 whitespace-nowrap shrink-0"
          >
            Close
          </button>
        )}
      </div>

      {!needsBootstrap && (
        <div className="flex items-center gap-1 p-1 bg-[#0B0F17] border border-slate-800 rounded-lg mb-5">
          <button
            type="button"
            onClick={() => {
              setMode('login');
              setError(null);
            }}
            className={`flex-1 flex items-center justify-center gap-1.5 px-3 py-1.5 text-xs font-medium rounded-md transition-colors whitespace-nowrap shrink-0 ${
              activeMode === 'login'
                ? 'bg-slate-800 text-slate-100'
                : 'text-slate-400 hover:text-slate-200'
            }`}
          >
            <KeyRound className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Sign In</span>
          </button>
          <button
            type="button"
            onClick={() => {
              setMode('register');
              setError(null);
            }}
            className={`flex-1 flex items-center justify-center gap-1.5 px-3 py-1.5 text-xs font-medium rounded-md transition-colors whitespace-nowrap shrink-0 ${
              activeMode === 'register'
                ? 'bg-slate-800 text-slate-100'
                : 'text-slate-400 hover:text-slate-200'
            }`}
          >
            <UserPlus className="w-3.5 h-3.5" aria-hidden="true" />
            <span>New Operator</span>
          </button>
        </div>
      )}

      <form onSubmit={handleSubmit} className="space-y-4">
        <div>
          <label
            htmlFor="auth-username"
            className="block text-xs font-medium text-slate-300 mb-1.5"
          >
            Operator Callsign
          </label>
          <input
            id="auth-username"
            type="text"
            required
            minLength={3}
            maxLength={24}
            autoComplete="username"
            placeholder="e.g. OverseerVoss"
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            className="w-full px-3 py-2 bg-[#0B0F17] border border-slate-800 rounded-lg text-sm text-slate-100 placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-emerald-500"
          />
        </div>

        <div>
          <label
            htmlFor="auth-password"
            className="block text-xs font-medium text-slate-300 mb-1.5"
          >
            Passphrase
          </label>
          <input
            id="auth-password"
            type="password"
            required
            minLength={8}
            autoComplete={activeMode === 'login' ? 'current-password' : 'new-password'}
            placeholder="Minimum 8 characters"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            className="w-full px-3 py-2 bg-[#0B0F17] border border-slate-800 rounded-lg text-sm text-slate-100 placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-emerald-500"
          />
        </div>

        {error && (
          <div className="p-3 bg-red-950/50 border border-red-900/70 rounded-lg text-xs text-red-200">
            {error}
          </div>
        )}

        <button
          type="submit"
          disabled={submitting}
          className="w-full flex items-center justify-center gap-2 px-4 py-2.5 bg-emerald-600 hover:bg-emerald-500 disabled:opacity-50 text-slate-950 font-semibold text-sm rounded-lg transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-emerald-400 whitespace-nowrap"
        >
          <ShieldCheck className="w-4 h-4" aria-hidden="true" />
          <span>
            {submitting
              ? 'Verifying...'
              : activeMode === 'bootstrap'
                ? 'Claim Overseer Role'
                : activeMode === 'register'
                  ? 'Register Account'
                  : 'Sign In'}
          </span>
        </button>
      </form>
    </div>
  );
}
