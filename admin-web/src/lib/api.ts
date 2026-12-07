import { env } from '$env/dynamic/public';

// Base URL backend Rust. Default produksi; dev lokal via .env:
// PUBLIC_API_BASE_URL=http://127.0.0.1:3101
export const API_BASE =
	env.PUBLIC_API_BASE_URL ?? 'https://aisenpai2api.app-premium.my.id';

export interface ApiError {
	code: string;
	message: string;
}

export class HttpError extends Error {
	status: number;
	code: string;
	constructor(status: number, code: string, message: string) {
		super(message);
		this.status = status;
		this.code = code;
	}
}

export interface Session {
	accessToken: string;
	refreshToken: string;
	email: string;
	role: string;
}

const ACCESS_KEY = 'aisenpai_admin_access';
const REFRESH_KEY = 'aisenpai_admin_refresh';
const EMAIL_KEY = 'aisenpai_admin_email';
const ROLE_KEY = 'aisenpai_admin_role';

export function getSession(): Session | null {
	if (typeof localStorage === 'undefined') return null;
	const accessToken = localStorage.getItem(ACCESS_KEY);
	const refreshToken = localStorage.getItem(REFRESH_KEY);
	const email = localStorage.getItem(EMAIL_KEY) ?? '';
	const role = localStorage.getItem(ROLE_KEY) ?? '';
	if (!accessToken || !refreshToken) return null;
	return { accessToken, refreshToken, email, role };
}

export function saveSession(s: Session): void {
	localStorage.setItem(ACCESS_KEY, s.accessToken);
	localStorage.setItem(REFRESH_KEY, s.refreshToken);
	localStorage.setItem(EMAIL_KEY, s.email);
	localStorage.setItem(ROLE_KEY, s.role);
}

export function clearSession(): void {
	localStorage.removeItem(ACCESS_KEY);
	localStorage.removeItem(REFRESH_KEY);
	localStorage.removeItem(EMAIL_KEY);
	localStorage.removeItem(ROLE_KEY);
}

async function parseBody(res: Response): Promise<unknown> {
	const text = await res.text();
	if (!text) return null;
	try {
		return JSON.parse(text);
	} catch {
		return { raw: text };
	}
}

function toError(res: Response, body: unknown): HttpError {
	const err = (body as { error?: ApiError } | null)?.error;
	return new HttpError(
		res.status,
		err?.code ?? 'unknown',
		err?.message ?? `HTTP ${res.status}`
	);
}

/** POST publik (tanpa token) — dipakai login OTP. */
export async function apiPublic<T>(path: string, body: unknown): Promise<T> {
	const res = await fetch(`${API_BASE}${path}`, {
		method: 'POST',
		headers: { 'Content-Type': 'application/json' },
		body: JSON.stringify(body)
	});
	const data = await parseBody(res);
	if (!res.ok) throw toError(res, data);
	return data as T;
}

/**
 * GET/POST dengan JWT. Bila 401: coba refresh token sekali lalu ulangi.
 * Bila refresh gagal: sesi dibersihkan, pemanggil mengarahkan ke /masuk.
 */
export async function apiAuth<T>(
	path: string,
	options: { method?: string; body?: unknown } = {}
): Promise<T> {
	const session = getSession();
	if (!session) throw new HttpError(401, 'unauthorized', 'login dulu');

	const doFetch = async (token: string) => {
		const headers: Record<string, string> = { Authorization: `Bearer ${token}` };
		if (options.body !== undefined) headers['Content-Type'] = 'application/json';
		return fetch(`${API_BASE}${path}`, {
			method: options.method ?? 'GET',
			headers,
			body: options.body !== undefined ? JSON.stringify(options.body) : undefined
		});
	};

	let res = await doFetch(session.accessToken);
	if (res.status === 401) {
		// Access JWT 15 menit — coba refresh (30 hari).
		const refreshRes = await fetch(`${API_BASE}/api/auth/refresh`, {
			method: 'POST',
			headers: { 'Content-Type': 'application/json' },
			body: JSON.stringify({ refresh_token: session.refreshToken })
		});
		if (!refreshRes.ok) {
			clearSession();
			throw new HttpError(401, 'unauthorized', 'sesi habis, login lagi');
		}
		const refreshData = (await parseBody(refreshRes)) as { access_token: string };
		const next: Session = { ...session, accessToken: refreshData.access_token };
		saveSession(next);
		res = await doFetch(next.accessToken);
	}
	const data = await parseBody(res);
	if (!res.ok) throw toError(res, data);
	return data as T;
}

// ---- Tipe data (sesuai backend/src/models/mod.rs, Modul 8) ----

export interface AdminUser {
	id: string;
	email: string;
	role: string;
	is_banned: boolean;
	tokens_this_week: number;
	created_at: string;
}

export interface AdminPayment {
	id: string;
	user_email: string;
	reference: string;
	tokopay_trx_id: string | null;
	channel: string;
	amount_idr: number;
	plan_slug: string;
	status: string;
	paid_at: string | null;
	created_at: string;
}

export interface UsageByRole {
	role: string;
	users: number;
	total_tokens: number;
}

export interface AdminUsageSummary {
	total_users: number;
	active_subscriptions: number;
	payments_paid_count: number;
	payments_paid_total_idr: number;
}

export interface AdminUsage {
	week_start: string;
	by_role: UsageByRole[];
	summary: AdminUsageSummary;
}

export interface AuditLog {
	id: string;
	actor_email: string | null;
	action: string;
	target_type: string | null;
	target_id: string | null;
	detail: Record<string, unknown> | null;
	created_at: string;
}

export interface MyUsage {
	week_start: string;
	total_tokens_estimated: number;
	limit: number | null;
	role: string;
	note: string;
}

// ---- Endpoint admin (kontrak §7) ----

export async function fetchUsers(params: { q?: string; limit?: number; offset?: number }) {
	const qs = new URLSearchParams();
	if (params.q) qs.set('q', params.q);
	qs.set('limit', String(params.limit ?? 20));
	qs.set('offset', String(params.offset ?? 0));
	return apiAuth<{ users: AdminUser[]; limit: number; offset: number }>(
		`/api/admin/users?${qs}`
	);
}

export async function changeUserRole(
	id: string,
	role: 'admin' | 'vip' | 'free'
): Promise<{ user_id: string; email: string; old_role: string; role: string }> {
	return apiAuth(`/api/admin/users/${id}/role`, { method: 'POST', body: { role } });
}

export async function fetchPayments(params: { limit?: number; offset?: number }) {
	const qs = new URLSearchParams();
	qs.set('limit', String(params.limit ?? 20));
	qs.set('offset', String(params.offset ?? 0));
	return apiAuth<{ payments: AdminPayment[]; limit: number; offset: number }>(
		`/api/admin/payments?${qs}`
	);
}

export async function fetchUsage(): Promise<AdminUsage> {
	return apiAuth('/api/admin/usage');
}

export async function fetchAuditLogs(params: { limit?: number; offset?: number }) {
	const qs = new URLSearchParams();
	qs.set('limit', String(params.limit ?? 20));
	qs.set('offset', String(params.offset ?? 0));
	return apiAuth<{ audit_logs: AuditLog[]; limit: number; offset: number }>(
		`/api/admin/audit-logs?${qs}`
	);
}

export async function fetchMyUsage(): Promise<MyUsage> {
	return apiAuth('/api/usage');
}

export function formatRupiah(n: number): string {
	return 'Rp' + n.toLocaleString('id-ID');
}

export function formatDate(iso: string | null): string {
	if (!iso) return '—';
	return new Date(iso).toLocaleString('id-ID', {
		day: 'numeric',
		month: 'short',
		year: 'numeric',
		hour: '2-digit',
		minute: '2-digit'
	});
}
