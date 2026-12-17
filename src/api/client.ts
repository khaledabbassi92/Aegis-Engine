import type {
  AdminOverviewResponse,
  AuthResponse,
  BootstrapStatusResponse,
  CatalogResponse,
  CommandOutput,
  DemoRunResponse,
  MeResponse,
  PlatformStatusResponse,
  RankEvaluationResponse,
  WorldStateResponse,
} from '../types/aegis';

async function apiRequest<T>(
  path: string,
  options: {
    method?: 'GET' | 'POST';
    token?: string | null;
    body?: unknown;
  } = {},
): Promise<T> {
  const headers: Record<string, string> = {};
  if (options.body !== undefined) {
    headers['Content-Type'] = 'application/json';
  }
  if (options.token) {
    headers['Authorization'] = `Bearer ${options.token}`;
  }

  const resp = await fetch(path, {
    method: options.method ?? 'GET',
    headers,
    body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
  });

  const text = await resp.text();
  let parsed: unknown = null;
  if (text) {
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = { error: text };
    }
  }

  if (!resp.ok) {
    const errMsg =
      parsed && typeof parsed === 'object' && 'error' in parsed
        ? String((parsed as { error: unknown }).error)
        : `Request failed with status ${resp.status}`;
    throw new Error(errMsg);
  }

  return parsed as T;
}

export function fetchBootstrapStatus(): Promise<BootstrapStatusResponse> {
  return apiRequest<BootstrapStatusResponse>('/api/v1/auth/bootstrap-status');
}

export function bootstrapOverseer(
  username: string,
  password: string,
): Promise<AuthResponse> {
  return apiRequest<AuthResponse>('/api/v1/auth/bootstrap-overseer', {
    method: 'POST',
    body: { username, password },
  });
}

export function loginOperator(username: string, password: string): Promise<AuthResponse> {
  return apiRequest<AuthResponse>('/api/v1/auth/login', {
    method: 'POST',
    body: { username, password },
  });
}

export function registerOperator(username: string, password: string): Promise<AuthResponse> {
  return apiRequest<AuthResponse>('/api/v1/auth/register', {
    method: 'POST',
    body: { username, password },
  });
}

export function fetchCurrentOperator(token: string): Promise<MeResponse> {
  return apiRequest<MeResponse>('/api/v1/auth/me', { token });
}

export function fetchCatalog(): Promise<CatalogResponse> {
  return apiRequest<CatalogResponse>('/api/v1/catalog');
}

export function fetchWorldState(): Promise<WorldStateResponse> {
  return apiRequest<WorldStateResponse>('/api/v1/world');
}

export function fetchAdminOverview(token: string): Promise<AdminOverviewResponse> {
  return apiRequest<AdminOverviewResponse>('/api/v1/admin/overview', { token });
}

export function dispatchServerCommand(
  token: string,
  command: string,
): Promise<CommandOutput> {
  return apiRequest<CommandOutput>('/api/v1/admin/command', {
    method: 'POST',
    token,
    body: { command },
  });
}

export function evaluateRankPermission(
  token: string,
  payload: { username: string; permission_node: string; server_id?: string },
): Promise<RankEvaluationResponse> {
  return apiRequest<RankEvaluationResponse>('/api/v1/ranks/evaluate', {
    method: 'POST',
    token,
    body: payload,
  });
}

export function fetchPlatformStatus(token?: string): Promise<PlatformStatusResponse> {
  return apiRequest<PlatformStatusResponse>('/api/platform/status', { token });
}

export function runHeadlessDemo(token: string): Promise<DemoRunResponse> {
  return apiRequest<DemoRunResponse>('/api/platform/demo', {
    method: 'POST',
    token,
    body: {},
  });
}

export function restartRustProcess(token: string): Promise<{ ok: boolean; message: string }> {
  return apiRequest<{ ok: boolean; message: string }>('/api/platform/restart-rust', {
    method: 'POST',
    token,
    body: {},
  });
}

export function buildWsUrl(): string {
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${proto}//${window.location.host}/ws`;
}
