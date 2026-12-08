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

/**
 * Simpan token dari fragment URL callback OAuth
 * (#access_token=...&refresh_token=...) ke localStorage admin.
 * Email + role dibaca dari klaim JWT (display-only — role efektif
 * tetap dicek ulang ke server lewat fetchMyUsage sebelum masuk dashboard).
 * Mengembalikan null bila fragment tidak berisi token lengkap.
 */
export function saveTokensFromFragment(hash: string): { email: string; role: string } | null {
	const params = new URLSearchParams(hash.startsWith('#') ? hash.slice(1) : hash);
	const access = params.get('access_token');
	const refresh = params.get('refresh_token');
	if (!access || !refresh) return null;
	let email = '';
	let role = 'free';
	try {
		const payload = access.split('.')[1];
		const json = JSON.parse(atob(payload.replace(/-/g, '+').replace(/_/g, '/')));
		if (typeof json.email === 'string') email = json.email;
		if (typeof json.role === 'string') role = json.role;
	} catch {
		/* abaikan — email/role diambil dari server sesudahnya */
	}
	saveSession({ accessToken: access, refreshToken: refresh, email, role });
	return { email, role };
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

// ---- Log upstream chat native (migrasi 0010) ----
export interface UpstreamChatLog {
	id: string;
	conversation_id: string | null;
	user_id: string | null;
	cookie_id: string | null;
	thread_id: string | null;
	prompt_text: string;
	response_text: string;
	outcome: string;
	first_token_ms: number | null;
	duration_ms: number | null;
	created_at: string;
	user_email: string | null;
	cookie_label: string | null;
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

export async function fetchUpstreamLogs(params: {
	limit?: number;
	offset?: number;
	conversation_id?: string;
	user_id?: string;
	cookie_id?: string;
	outcome?: string;
}) {
	const qs = new URLSearchParams();
	qs.set('limit', String(params.limit ?? 20));
	qs.set('offset', String(params.offset ?? 0));
	if (params.conversation_id) qs.set('conversation_id', params.conversation_id);
	if (params.user_id) qs.set('user_id', params.user_id);
	if (params.cookie_id) qs.set('cookie_id', params.cookie_id);
	if (params.outcome) qs.set('outcome', params.outcome);
	return apiAuth<{ upstream_logs: UpstreamChatLog[]; limit: number; offset: number }>(
		`/api/admin/upstream-logs?${qs}`
	);
}

export async function fetchUpstreamLog(id: string): Promise<{ upstream_log: UpstreamChatLog }> {
	return apiAuth(`/api/admin/upstream-logs/${encodeURIComponent(id)}`);
}

export async function fetchMyUsage(): Promise<MyUsage> {
	return apiAuth('/api/usage');
}

// ---- Cookie upstream (Modul 10) ----
// PERINGATAN: nilai header cookie TIDAK PERNAH lewat API ini —
// respons hanya berisi metadata (label, nama cookie, status).

export interface UpstreamCookie {
	id: string;
	label: string;
	is_guest: boolean;
	cookie_names: string[];
	status: 'active' | 'dead' | 'rate_limited' | 'blocked' | 'disabled';
	expires_at: string | null;
	last_checked_at: string | null;
	last_used_at: string | null;
	use_count: number;
	rotation_noted_at: string | null;
	last_rotation_names: string[];
	expires_soon: boolean;
	last_error: string | null;
	created_at: string;
	updated_at: string;
	/** Sisa token upstream tersimpan di DB (diisi probe usage-refresh /
	 *  cek manual; null = belum pernah dicek). */
	token_percent_used: number | null;
	token_status: 'sufficient' | 'exhausted' | 'unknown' | null;
	token_checked_at: string | null;
	/** Label upstream dari probe terakhir (migrasi 0009), mis. "0% used (1B tokens left)". */
	token_label: string | null;
}

export interface CookieAssignment {
	cookie_id: string;
	label: string;
	is_guest: boolean;
	cookie_names: string[];
	status: string;
	slot: number;
	assigned_at: string;
}

export interface AffectedUser {
	user_id: string;
	email: string;
	role: string;
	slot: number;
	assigned_at: string;
	pinned_conversations: number;
}

export interface CookieTestResult {
	ok: boolean;
	vm_state: string | null;
	error: string | null;
}

export async function fetchCookies(): Promise<{ cookies: UpstreamCookie[] }> {
	return apiAuth('/api/admin/cookies');
}

export async function addCookie(body: {
	label: string;
	cookie_header?: string;
	cookies_json?: { name: string; value: string }[];
	is_guest?: boolean;
}): Promise<{ cookie: UpstreamCookie; test: CookieTestResult; warnings: string[] }> {
	return apiAuth('/api/admin/cookies', { method: 'POST', body });
}

export async function fetchCookie(
	id: string
): Promise<{ cookie: UpstreamCookie; affected_users: AffectedUser[] }> {
	return apiAuth(`/api/admin/cookies/${id}`);
}

/** Pengguna yang pernah terhubung ke cookie ini (migrasi 0006). */
export interface CookiePinnedUser {
	user_id: string;
	email: string;
	role: string;
	pinned_conversations: number;
	last_used: string;
}

export interface CookieGuestSeen {
	/** 12 karakter pertama hash SHA-256 device — hash utuh tidak
	 *  pernah keluar dari server. */
	device_hash_prefix: string;
	first_seen: string;
	last_seen: string;
	chat_count: number;
}

export async function fetchCookieGuestUsers(id: string): Promise<{
	cookie_id: string;
	label: string;
	login_users: CookiePinnedUser[];
	guest_seen: CookieGuestSeen[];
}> {
	return apiAuth(`/api/admin/cookies/${id}/guest-users`);
}

export async function patchCookie(
	id: string,
	body: { label?: string; is_guest?: boolean }
): Promise<{ cookie: UpstreamCookie }> {
	return apiAuth(`/api/admin/cookies/${id}`, { method: 'PATCH', body });
}

export async function deleteCookie(id: string): Promise<{ deleted: boolean }> {
	return apiAuth(`/api/admin/cookies/${id}`, { method: 'DELETE' });
}

export async function replaceCookieHeader(
	id: string,
	body: { cookie_header?: string; cookies_json?: { name: string; value: string }[] }
): Promise<{ cookie: UpstreamCookie; test: CookieTestResult; warnings: string[] }> {
	return apiAuth(`/api/admin/cookies/${id}/header`, { method: 'POST', body });
}

export async function testCookie(
	id: string
): Promise<{ ok: boolean; vm_state: string | null; status_baru: string; detail: string }> {
	return apiAuth(`/api/admin/cookies/${id}/test`, { method: 'POST', body: {} });
}

export async function refreshCookie(
	id: string
): Promise<{ ok: boolean; vm_state: string | null; status_baru: string; detail: string }> {
	return apiAuth(`/api/admin/cookies/${id}/refresh`, { method: 'POST', body: {} });
}

// ---- Sisa token upstream (Modul 10 Fase 2 — probe Server Action) ----
// Angka MENTAH dari upstream (tanpa interpretasi topup). status:
// sufficient | exhausted | unknown (unknown = bentuk respons tak dikenal,
// bukan vonis mati — lihat docs/06 §15).
export interface CookieUsage {
	status: 'sufficient' | 'exhausted' | 'unknown';
	subscription_type: string | null;
	tier_id: string | null;
	tier_name: string | null;
	tier_code: string | null;
	tier_is_paid: boolean | null;
	tier_rank: number | null;
	usage_state: string | null;
	percent_used: number | null;
	resets_at: number | null;
	quota_status: string | null;
	status_subtitle: string | null;
	topup_balance: number | null;
	topup_total: number | null;
	topup_row_label: string | null;
	note: string | null;
}

export async function getCookieUsage(
	id: string
): Promise<{ cookie_id: string; label: string; status: string; usage: CookieUsage }> {
	return apiAuth(`/api/admin/cookies/${id}/usage`);
}

/**
 * Probe sisa token SEMUA cookie sekaligus (sequential di server —
 * bisa agak lama; pemanggil tampilkan state loading).
 */
export interface CookieUsageRefreshResult {
	cookie_id: string;
	label: string;
	status: string;
}

export async function refreshAllCookieUsage(): Promise<{
	total: number;
	ok: number;
	exhausted: number;
	unknown: number;
	results: CookieUsageRefreshResult[];
}> {
	return apiAuth('/api/admin/cookies/usage-refresh', { method: 'POST', body: {} });
}

export async function testChatCookie(
	id: string,
	prompt?: string
): Promise<{ ok: boolean; first_token_ms: number | null; snippet: string; detail: string | null }> {
	return apiAuth(`/api/admin/cookies/${id}/test-chat`, {
		method: 'POST',
		body: { prompt: prompt ?? 'ping' }
	});
}

export async function fetchUserCookies(
	id: string
): Promise<{ user_id: string; email: string; role: string; assignments: CookieAssignment[] }> {
	return apiAuth(`/api/admin/users/${id}/cookies`);
}

export async function addUserCookie(
	id: string,
	body: { cookie_id: string; slot: number }
): Promise<{ user_id: string; email: string; cookie_id: string; slot: number }> {
	return apiAuth(`/api/admin/users/${id}/cookies`, { method: 'POST', body });
}

export async function removeUserCookie(
	id: string,
	cookieId: string
): Promise<{ removed: boolean }> {
	return apiAuth(`/api/admin/users/${id}/cookies/${cookieId}`, { method: 'DELETE' });
}

// ---- Paket langganan + metode pembayaran (admin) ----

export interface PlanAdmin {
	slug: string;
	display_name: string;
	description: string | null;
	features: string[];
	weekly_token_limit: number | null;
	price_idr: number;
	original_price_idr: number;
	discount_percent: number;
	duration_days: number;
	max_message_chars: number | null;
	max_messages_per_conversation: number | null;
	is_highlighted: boolean;
	is_active: boolean;
	sort_order: number;
}

export interface PlanCreateBody {
	slug: string;
	display_name: string;
	description?: string;
	features?: string[];
	weekly_token_limit: number | null;
	price_idr: number;
	original_price_idr: number;
	discount_percent: number;
	duration_days: number;
	max_message_chars: number | null;
	max_messages_per_conversation: number | null;
	is_highlighted?: boolean;
	is_active?: boolean;
	sort_order?: number;
}

export type PlanUpdateBody = Partial<Omit<PlanCreateBody, 'slug'>>;

export async function fetchAdminPlans(): Promise<{ plans: PlanAdmin[] }> {
	return apiAuth('/api/admin/plans');
}

export async function createPlan(body: PlanCreateBody): Promise<{ plan: PlanAdmin }> {
	return apiAuth('/api/admin/plans', { method: 'POST', body });
}

export async function updatePlan(
	slug: string,
	body: PlanUpdateBody
): Promise<{ plan: PlanAdmin }> {
	return apiAuth(`/api/admin/plans/${encodeURIComponent(slug)}`, { method: 'PATCH', body });
}

export async function deletePlan(slug: string): Promise<{ deleted: boolean }> {
	return apiAuth(`/api/admin/plans/${encodeURIComponent(slug)}`, { method: 'DELETE' });
}

export type PaymentMethodCategory =
	| 'qris'
	| 'ewallet'
	| 'virtual_account'
	| 'pulsa'
	| 'retail';

export interface PaymentMethodAdmin {
	code: string;
	label: string;
	category: PaymentMethodCategory;
	is_active: boolean;
	sort_order: number;
}

export interface PaymentMethodCreateBody {
	code: string;
	label: string;
	category: PaymentMethodCategory;
	is_active?: boolean;
	sort_order?: number;
}

export type PaymentMethodUpdateBody = Partial<
	Omit<PaymentMethodCreateBody, 'code'>
>;

export async function fetchAdminPaymentMethods(): Promise<{
	methods: PaymentMethodAdmin[];
}> {
	return apiAuth('/api/admin/payment-methods');
}

export async function createPaymentMethod(
	body: PaymentMethodCreateBody
): Promise<{ method: PaymentMethodAdmin }> {
	return apiAuth('/api/admin/payment-methods', { method: 'POST', body });
}

export async function updatePaymentMethod(
	code: string,
	body: PaymentMethodUpdateBody
): Promise<{ method: PaymentMethodAdmin }> {
	return apiAuth(`/api/admin/payment-methods/${encodeURIComponent(code)}`, {
		method: 'PATCH',
		body
	});
}

// Locale tampilan mengikuti preferensi bahasa dashboard ("aisenpai-lang").
// Guard localStorage: fungsi ini bisa dipanggil saat SSR.
function adminLocale(): 'id-ID' | 'en-US' {
	if (typeof localStorage === 'undefined') return 'id-ID';
	try {
		const raw = localStorage.getItem('aisenpai-lang');
		if (raw === 'en') return 'en-US';
		if (raw === 'id') return 'id-ID';
		if (typeof navigator !== 'undefined' && !navigator.language.toLowerCase().startsWith('id'))
			return 'en-US';
	} catch {
		/* abaikan */
	}
	return 'id-ID';
}

export function formatRupiah(n: number): string {
	return 'Rp' + n.toLocaleString(adminLocale());
}

export function formatDate(iso: string | null): string {
	if (!iso) return '—';
	return new Date(iso).toLocaleString(adminLocale(), {
		day: 'numeric',
		month: 'short',
		year: 'numeric',
		hour: '2-digit',
		minute: '2-digit'
	});
}
