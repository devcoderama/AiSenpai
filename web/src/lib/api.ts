// AiSenpai API client — web HANYA memanggil backend Rust.
// TIDAK ADA secret/key upstream di sini: MUSE2API_KEY, TOKOPAY_SECRET,
// JWT_SECRET semuanya tinggal di server (env VPS).
import { browser } from '$app/environment';
import { env } from '$env/dynamic/public';
import { writable } from 'svelte/store';

export const API_BASE =
	env.PUBLIC_API_BASE_URL ?? 'https://aisenpai2api.app-premium.my.id';

const LS_ACCESS = 'aisenpai_access';
const LS_REFRESH = 'aisenpai_refresh';
const LS_USER = 'aisenpai_user';
const LS_DEVICE = 'aisenpai_device_id';

export interface User {
	id: string;
	email: string;
	role: string;
}

export interface Conversation {
	id: string;
	title: string | null;
	model_slug: string;
	created_at: string;
	updated_at: string;
}

export interface ChatMessage {
	id?: string;
	role: 'user' | 'assistant' | 'system';
	content: string;
	created_at?: string;
}

export interface Usage {
	week_start: string;
	total_tokens_estimated: number;
	limit: number | null;
	role: string;
	note: string;
}

export interface ApiKeyRow {
	id: string;
	name: string;
	key_prefix: string;
	is_active: boolean;
	last_used_at: string | null;
	created_at: string;
}

export interface Payment {
	id: string;
	reference: string;
	channel: string;
	amount_idr: number;
	plan_slug: string;
	status: string;
	checkout_url: string | null;
	qr_url: string | null;
	va_number: string | null;
	expires_at: string | null;
	paid_at: string | null;
	created_at: string;
}

export interface Model {
	id: string;
	object: string;
	status: 'available' | 'coming_soon' | 'disabled';
}

export class ApiError extends Error {
	code: string;
	status: number;
	constructor(status: number, code: string, message: string) {
		super(message);
		this.status = status;
		this.code = code;
	}
}

// ---------------------------------------------------------------------------
// Penyimpanan token + device id (localStorage, client-side saja)
// ---------------------------------------------------------------------------

function lsGet(key: string): string | null {
	if (!browser) return null;
	try {
		return localStorage.getItem(key);
	} catch {
		return null;
	}
}
function lsSet(key: string, value: string) {
	if (!browser) return;
	try {
		localStorage.setItem(key, value);
	} catch {
		/* abaikan (mode privat) */
	}
}
function lsDel(key: string) {
	if (!browser) return;
	try {
		localStorage.removeItem(key);
	} catch {
		/* abaikan */
	}
}

export function getAccessToken(): string | null {
	return lsGet(LS_ACCESS);
}
export function getRefreshToken(): string | null {
	return lsGet(LS_REFRESH);
}
export function getStoredUser(): User | null {
	const raw = lsGet(LS_USER);
	if (!raw) return null;
	try {
		return JSON.parse(raw) as User;
	} catch {
		return null;
	}
}

/**
 * Store reaktif user yang login — dipakai topbar/layout supaya langsung
 * update sesudah login/logout tanpa reload halaman.
 */
export const authUser = writable<User | null>(getStoredUser());

/**
 * Baca klaim JWT (sub/email/role) dari payload token — HANYA untuk
 * tampilan (nama/role di UI). Server memverifikasi signature di setiap
 * request; client tidak pernah mempercayai klaim ini untuk otorisasi.
 */
export function userFromToken(access: string): User | null {
	try {
		const payload = access.split('.')[1];
		const json = JSON.parse(atob(payload.replace(/-/g, '+').replace(/_/g, '/')));
		if (typeof json.sub === 'string' && typeof json.email === 'string') {
			return { id: json.sub, email: json.email, role: json.role ?? 'free' };
		}
		return null;
	} catch {
		return null;
	}
}

export function isLoggedIn(): boolean {
	return !!getAccessToken();
}

/** Device id tamu — dibuat sekali, dipakai terus (header X-Device-Id). */
export function getDeviceId(): string {
	let id = lsGet(LS_DEVICE);
	if (!id) {
		id =
			typeof crypto !== 'undefined' && 'randomUUID' in crypto
				? crypto.randomUUID()
				: `guest-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
		lsSet(LS_DEVICE, id);
	}
	return id;
}

export function saveLogin(access: string, refresh: string, user: User) {
	lsSet(LS_ACCESS, access);
	lsSet(LS_REFRESH, refresh);
	lsSet(LS_USER, JSON.stringify(user));
	authUser.set(user);
}

export function saveTokensFromFragment(hash: string): boolean {
	// Format: #access_token=...&refresh_token=...
	const params = new URLSearchParams(hash.startsWith('#') ? hash.slice(1) : hash);
	const access = params.get('access_token');
	const refresh = params.get('refresh_token');
	if (!access || !refresh) return false;
	lsSet(LS_ACCESS, access);
	lsSet(LS_REFRESH, refresh);
	// User untuk tampilan: decode klaim JWT (display-only).
	const user = userFromToken(access);
	if (user) {
		lsSet(LS_USER, JSON.stringify(user));
		authUser.set(user);
	} else {
		lsDel(LS_USER);
		authUser.set(null);
	}
	return true;
}

export function clearLogin() {
	lsDel(LS_ACCESS);
	lsDel(LS_REFRESH);
	lsDel(LS_USER);
	authUser.set(null);
}

// ---------------------------------------------------------------------------
// fetch dengan auth + auto-refresh saat 401
// ---------------------------------------------------------------------------

async function refreshAccessToken(): Promise<boolean> {
	const refresh = getRefreshToken();
	if (!refresh) return false;
	try {
		const res = await fetch(`${API_BASE}/api/auth/refresh`, {
			method: 'POST',
			headers: { 'Content-Type': 'application/json' },
			body: JSON.stringify({ refresh_token: refresh })
		});
		if (!res.ok) return false;
		const data = await res.json();
		if (data.access_token) {
			lsSet(LS_ACCESS, data.access_token);
			return true;
		}
		return false;
	} catch {
		return false;
	}
}

export interface FetchOptions {
	method?: string;
	body?: unknown;
	/** default: true bila ada token tersimpan */
	auth?: boolean;
	/** kirim X-Device-Id (untuk tamu) — default: true */
	device?: boolean;
	/** coba refresh token sekali saat 401 — default: true */
	autoRefresh?: boolean;
}

export async function apiFetch<T>(path: string, opts: FetchOptions = {}): Promise<T> {
	const method = opts.method ?? 'GET';
	const useAuth = opts.auth ?? true;
	const useDevice = opts.device ?? true;
	const autoRefresh = opts.autoRefresh ?? true;

	const doFetch = async (): Promise<Response> => {
		const headers: Record<string, string> = {};
		if (opts.body !== undefined) headers['Content-Type'] = 'application/json';
		const token = getAccessToken();
		if (useAuth && token) headers['Authorization'] = `Bearer ${token}`;
		if (useDevice) headers['X-Device-Id'] = getDeviceId();
		return fetch(`${API_BASE}${path}`, {
			method,
			headers,
			body: opts.body !== undefined ? JSON.stringify(opts.body) : undefined
		});
	};

	let res = await doFetch();
	if (res.status === 401 && useAuth && autoRefresh && getRefreshToken()) {
		if (await refreshAccessToken()) {
			res = await doFetch();
		}
	}
	if (!res.ok) {
		let code = 'request_failed';
		let message = `HTTP ${res.status}`;
		try {
			const data = await res.json();
			if (data?.error) {
				code = data.error.code ?? code;
				message = data.error.message ?? message;
			}
		} catch {
			/* biarkan pesan default */
		}
		if (res.status === 401) clearLogin();
		throw new ApiError(res.status, code, message);
	}
	if (res.status === 204) return undefined as T;
	return (await res.json()) as T;
}

// ---------------------------------------------------------------------------
// Auth
// ---------------------------------------------------------------------------

export async function emailStart(email: string): Promise<{ message: string }> {
	return apiFetch('/api/auth/email/start', {
		method: 'POST',
		body: { email },
		auth: false
	});
}

export async function emailFinish(
	email: string,
	code: string
): Promise<{ access_token: string; refresh_token: string; user: User }> {
	const data = await apiFetch<{ access_token: string; refresh_token: string; user: User }>(
		'/api/auth/email/finish',
		{ method: 'POST', body: { email, code }, auth: false }
	);
	saveLogin(data.access_token, data.refresh_token, data.user);
	return data;
}

export async function logout(): Promise<void> {
	const refresh = getRefreshToken();
	if (refresh) {
		try {
			await apiFetch('/api/auth/logout', {
				method: 'POST',
				body: { refresh_token: refresh },
				autoRefresh: false
			});
		} catch {
			/* tetap hapus token lokal */
		}
	}
	clearLogin();
}

/** Pindahkan history tamu ke akun yang baru login. */
export async function migrateGuest(): Promise<number> {
	try {
		const data = await apiFetch<{ migrated_conversations: number }>('/api/auth/migrate-guest', {
			method: 'POST',
			body: {}
		});
		return data.migrated_conversations ?? 0;
	} catch {
		return 0;
	}
}

export function oauthStartUrl(provider: 'google' | 'github', redirect = '/auth/callback'): string {
	return `${API_BASE}/api/auth/${provider}?redirect=${encodeURIComponent(redirect)}`;
}

// ---------------------------------------------------------------------------
// Chat + conversations + usage + models
// ---------------------------------------------------------------------------

export async function listConversations(): Promise<Conversation[]> {
	const data = await apiFetch<{ data: Conversation[] }>('/api/conversations');
	return data.data ?? [];
}

export async function getConversation(id: string): Promise<{
	conversation: Conversation;
	messages: ChatMessage[];
}> {
	return apiFetch(`/api/conversations/${id}`);
}

export async function deleteConversation(id: string): Promise<void> {
	await apiFetch(`/api/conversations/${id}`, { method: 'DELETE' });
}

export async function getUsage(): Promise<Usage> {
	return apiFetch('/api/usage');
}

export async function getModels(): Promise<Model[]> {
	const data = await apiFetch<{ data: Model[] }>('/api/models', { auth: false });
	return data.data ?? [];
}

export interface StreamCallbacks {
	onMeta?: (conversationId: string) => void;
	onToken?: (text: string) => void;
	onDone?: () => void;
	onError?: (err: Error) => void;
}

/**
 * Kirim pesan dengan streaming SSE.
 * Event pertama: `event: meta` berisi {"conversation_id": "..."}.
 * Lalu chunk OpenAI `data: {"choices":[{"delta":{"content":"..."}}]}`,
 * diakhiri `data: [DONE]`.
 */
export async function streamChat(
	body: { conversation_id: string | null; model: string; messages: ChatMessage[] },
	cb: StreamCallbacks,
	fallbackNonStream = true
): Promise<void> {
	const headers: Record<string, string> = { 'Content-Type': 'application/json' };
	const token = getAccessToken();
	if (token) headers['Authorization'] = `Bearer ${token}`;
	headers['X-Device-Id'] = getDeviceId();

	const doStream = async (accessToken: string | null): Promise<Response> => {
		const h = { ...headers };
		if (accessToken) h['Authorization'] = `Bearer ${accessToken}`;
		else delete h['Authorization'];
		return fetch(`${API_BASE}/api/chat`, {
			method: 'POST',
			headers: h,
			body: JSON.stringify({ ...body, stream: true })
		});
	};

	// Fallback non-stream: dipakai bila server menolak streaming ATAU
	// bila stream berakhir tanpa satu token pun (mis. upstream dummy
	// yang membalas JSON biasa, bukan SSE). Jawaban tetap tampil.
	// `reqBody` bisa ditimpa: untuk kasus stream-kosong, conversation
	// dibuat baru (conversation_id null) supaya pesan user tidak
	// tersimpan dua kali di conversation yang sama.
	const fetchNonStream = async (
		reqBody: { conversation_id: string | null; model: string; messages: ChatMessage[] } = body
	): Promise<boolean> => {
		try {
			const data = await apiFetch<{
				choices: { message: { content: string } }[];
				conversation_id?: string;
			}>('/api/chat', { method: 'POST', body: { ...reqBody, stream: false } });
			if (data.conversation_id && cb.onMeta) cb.onMeta(data.conversation_id);
			const content = data.choices?.[0]?.message?.content ?? '';
			if (content && cb.onToken) cb.onToken(content);
			return content.length > 0;
		} catch {
			return false;
		}
	};

	let res = await doStream(token);
	if (res.status === 401 && getRefreshToken() && (await refreshAccessToken())) {
		res = await doStream(getAccessToken());
	}
	if (!res.ok) {
		// Fallback non-stream bila server menolak streaming (jarang).
		if (fallbackNonStream && (await fetchNonStream())) {
			if (cb.onDone) cb.onDone();
			return;
		}
		let message = `HTTP ${res.status}`;
		try {
			const data = await res.json();
			if (data?.error?.message) message = data.error.message;
		} catch {
			/* abaikan */
		}
		if (cb.onError) cb.onError(new ApiError(res.status, 'request_failed', message));
		return;
	}

	const reader = res.body?.getReader();
	if (!reader) {
		if (cb.onError) cb.onError(new Error('Streaming tidak tersedia di browser ini.'));
		return;
	}
	const decoder = new TextDecoder();
	let buffer = '';
	let currentEvent = '';
	let gotAnyToken = false;
	let metaId: string | null = null;
	// Stream sudah membuat conversation di server (pesan user tersimpan)
	// tapi tanpa jawaban — bila fallback non-stream dipakai, conversation
	// yatim itu dihapus supaya tidak menggantung tanpa balasan.
	const fallbackAfterEmptyStream = async (): Promise<void> => {
		if (gotAnyToken || !fallbackNonStream) return;
		const orphanId = metaId;
		await fetchNonStream({ ...body, conversation_id: null });
		if (orphanId) {
			try {
				await apiFetch(`/api/conversations/${orphanId}`, { method: 'DELETE' });
			} catch {
				/* abaikan — conversation yatim bisa dihapus manual */
			}
		}
	};
	try {
		for (;;) {
			const { done, value } = await reader.read();
			if (done) break;
			buffer += decoder.decode(value, { stream: true });
			let idx: number;
			while ((idx = buffer.indexOf('\n')) >= 0) {
				const line = buffer.slice(0, idx).trim();
				buffer = buffer.slice(idx + 1);
				if (line === '') {
					currentEvent = '';
					continue;
				}
				if (line.startsWith('event:')) {
					currentEvent = line.slice(6).trim();
					continue;
				}
				if (line.startsWith('data:')) {
					const payload = line.slice(5).trim();
					if (payload === '[DONE]') {
						await fallbackAfterEmptyStream();
						if (cb.onDone) cb.onDone();
						return;
					}
					try {
						const json = JSON.parse(payload);
						if (currentEvent === 'meta') {
							if (json.conversation_id) {
								metaId = json.conversation_id;
								if (cb.onMeta) cb.onMeta(json.conversation_id);
							}
						} else {
							const delta = json.choices?.[0]?.delta?.content;
							if (typeof delta === 'string' && delta && cb.onToken) {
								gotAnyToken = true;
								cb.onToken(delta);
							}
							// Respons non-stream yang lolos sebagai satu chunk:
							const content = json.choices?.[0]?.message?.content;
							if (typeof content === 'string' && content && cb.onToken) {
								gotAnyToken = true;
								cb.onToken(content);
							}
						}
					} catch {
						/* baris bukan JSON — abaikan */
					}
				}
			}
		}
		// Stream ditutup tanpa [DONE] — bila belum ada token, coba non-stream.
		await fallbackAfterEmptyStream();
		if (cb.onDone) cb.onDone();
	} catch (e) {
		if (cb.onError) cb.onError(e instanceof Error ? e : new Error(String(e)));
	}
}

// ---------------------------------------------------------------------------
// API keys
// ---------------------------------------------------------------------------

export async function listKeys(): Promise<ApiKeyRow[]> {
	const data = await apiFetch<{ data: ApiKeyRow[] }>('/api/keys');
	return data.data ?? [];
}

export async function createKey(name: string): Promise<{
	id: string;
	name: string;
	key: string;
	key_prefix: string;
	note: string;
}> {
	return apiFetch('/api/keys', { method: 'POST', body: { name } });
}

export async function revokeKey(id: string): Promise<void> {
	await apiFetch(`/api/keys/${id}`, { method: 'DELETE' });
}

// ---------------------------------------------------------------------------
// Pembayaran (Tokopay)
// ---------------------------------------------------------------------------

export interface PaymentCreateResult {
	payment_id: string;
	reference: string;
	amount_idr: number;
	channel: string;
	status: string;
	checkout_url: string | null;
	qr_url: string | null;
	va_number: string | null;
	expires_at: string | null;
}

export const PAYMENT_CHANNELS = [
	'QRIS',
	'DANA',
	'GOPAY',
	'SHOPEEPAY',
	'BRIVA',
	'BCAVA',
	'BNIVA',
	'MANDIRIVA',
	'ALFAMART',
	'INDOMARET'
] as const;

export async function createPayment(channel: string): Promise<PaymentCreateResult> {
	return apiFetch('/api/payments/create', {
		method: 'POST',
		body: { plan: 'vip', channel }
	});
}

export async function getPayment(id: string): Promise<{ payment: Payment }> {
	return apiFetch(`/api/payments/${id}`);
}

export async function checkPayment(id: string): Promise<{
	payment: Payment;
	gateway_status?: string;
}> {
	return apiFetch(`/api/payments/${id}/check`, { method: 'POST', body: {} });
}

export async function listMyPayments(): Promise<Payment[]> {
	const data = await apiFetch<{ data: Payment[] }>('/api/payments');
	return data.data ?? [];
}

export function formatRupiah(n: number): string {
	return 'Rp' + n.toLocaleString('id-ID');
}
