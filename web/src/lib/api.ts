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
	attachments?: Attachment[];
}

/** Satu lampiran (dari POST /api/uploads / GET conversation). */
export interface Attachment {
	id: string;
	filename: string;
	mime: string;
	size: number;
	kind: 'image' | 'video' | 'file';
	url: string;
}

export interface Usage {
	week_start: string;
	total_tokens_estimated: number;
	limit: number | null;
	remaining_tokens: number | null;
	percent_used: number;
	reset_at: string;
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

export interface Plan {
	slug: string;
	display_name: string;
	description: string;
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

export type PaymentMethodCategory =
	| 'qris'
	| 'ewallet'
	| 'virtual_account'
	| 'pulsa'
	| 'retail';

export interface PaymentMethod {
	code: string;
	label: string;
	category: PaymentMethodCategory;
	is_active: boolean;
	sort_order: number;
}

export async function fetchPlans(): Promise<Plan[]> {
	const data = await apiFetch<{ plans: Plan[] }>('/api/plans');
	return (data.plans ?? [])
		.filter((p) => p.is_active)
		.sort((a, b) => a.sort_order - b.sort_order);
}

export async function fetchPaymentMethods(): Promise<PaymentMethod[]> {
	const data = await apiFetch<{ methods: PaymentMethod[] }>('/api/payment-methods');
	return (data.methods ?? [])
		.filter((m) => m.is_active)
		.sort((a, b) => a.sort_order - b.sort_order);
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
// Penyimpanan sesi (localStorage, client-side saja) — COOKIE AUTH
// ---------------------------------------------------------------------------
// Token TIDAK LAGI disimpan di localStorage: access/refresh JWT hidup
// di cookie HttpOnly (`aisenpai_access` / `aisenpai_refresh`) yang
// disetel server; browser mengirimnya otomatis (credentials: 'include').
// Yang tersimpan di sini hanya info user (tampilan) + device id tamu.
// Kunci token lama (LS_ACCESS/LS_REFRESH) dipertahankan HANYA untuk
// dibersihkan sekali saat login/logout — supaya token legacy tidak
// tertinggal membingungkan.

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
 * Apakah (menurut UI) user login — dari info user tersimpan, BUKAN
 * token. Server tetap sumber kebenaran sesi: request yang 401 akan
 * membersihkan info ini (lihat apiFetch).
 */
export function isLoggedIn(): boolean {
	return !!getStoredUser();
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

/**
 * Simpan sesi login: HANYA info user. Token hidup di cookie HttpOnly
 * (disetel server lewat Set-Cookie); token legacy di localStorage
 * dibersihkan supaya tidak tertinggal.
 */
export function saveLogin(user: User) {
	lsSet(LS_USER, JSON.stringify(user));
	lsDel(LS_ACCESS);
	lsDel(LS_REFRESH);
	authUser.set(user);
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

/**
 * Refresh access cookie lewat cookie `aisenpai_refresh` (server membaca
 * cookie; body `{}` saja). Berhasil = cookie access baru sudah disetel
 * server. Tidak ada token yang dibaca/disimpan di client.
 */
async function refreshAccessToken(): Promise<boolean> {
	try {
		const res = await fetch(`${API_BASE}/api/auth/refresh`, {
			method: 'POST',
			headers: { 'Content-Type': 'application/json' },
			credentials: 'include',
			body: '{}'
		});
		return res.ok;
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
		if (useDevice) headers['X-Device-Id'] = getDeviceId();
		// Cookie HttpOnly dikirim otomatis (credentials: 'include').
		// TIDAK ADA lagi header Authorization dari localStorage.
		return fetch(`${API_BASE}${path}`, {
			method,
			headers,
			credentials: 'include',
			body: opts.body !== undefined ? JSON.stringify(opts.body) : undefined
		});
	};

	let res = await doFetch();
	if (res.status === 401 && useAuth && autoRefresh) {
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
	// Token di respons diabaikan web client — sesi hidup di cookie
	// HttpOnly (disetel server). Hanya info user yang disimpan.
	saveLogin(data.user);
	return data;
}

/**
 * Ambil user yang login dari server (GET /api/auth/me) — dipakai
 * halaman callback OAuth (tanpa token di fragment) + pemulihan sesi.
 * Menyimpan info user ke localStorage + store.
 */
export async function fetchMe(): Promise<User> {
	const data = await apiFetch<{ id: string; email: string; role: string }>('/api/auth/me');
	const user: User = { id: data.id, email: data.email, role: data.role };
	saveLogin(user);
	return user;
}

export async function logout(): Promise<void> {
	try {
		// Server membaca refresh token dari cookie; body `{}` saja.
		await apiFetch('/api/auth/logout', {
			method: 'POST',
			body: {},
			autoRefresh: false
		});
	} catch {
		/* tetap hapus sesi lokal */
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
	/** Tamu ephemeral: id thread upstream untuk dilanjutkan di turn
	 *  berikut (dikirim client, TIDAK disimpan server). */
	onThreadId?: (threadId: string) => void;
	onToken?: (text: string) => void;
	/** Progres generate media (v1): event SSE `media_progress` dari server. */
	onMediaProgress?: (info: { kind: 'image' | 'video'; progress: number | null }) => void;
	onDone?: () => void;
	onError?: (err: Error) => void;
}

/**
 * Buat id sesi ephemeral baru untuk chat tamu — SATU id per chat tamu
 * (bukan per turn). Jatah tamu (5 chat baru/30 mnt) dihitung dari id
 * ini: turn lanjutan dalam sesi yang sama tidak memakan jatah baru.
 * Id TIDAK disimpan di server sebagai isi — hanya dicatat di
 * `guest_ephemeral_sessions` sebagai penanda jatah. Hilang saat
 * refresh (bersama riwayat chat tamu).
 */
export function newEphemeralSessionId(): string {
	return `guest-${crypto.randomUUID()}`;
}

/**
 * Kirim pesan dengan streaming SSE.
 * Event pertama: `event: meta` berisi {"conversation_id": "..."}.
 * Tamu ephemeral: meta berisi {"conversation_id":null,"ephemeral":true}
 * dan server mengirim `event: thread` {"upstream_thread_id": "..."}
 * sesudah selesai — simpan thread itu dan kirim lagi di turn berikut
 * supaya thread upstream berlanjut dalam sesi.
 * Lalu chunk OpenAI `data: {"choices":[{"delta":{"content":"..."}}]}`,
 * diakhiri `data: [DONE]`. Jalur media (v1) menyisipkan event
 * `media_progress` {"type":"media_progress","kind":"image"|"video",
 * "progress":0..100|null} selama polling, lalu delta teks balasan
 * ("Ini gambarnya.") + [DONE]; galeri lampiran dimuat ulang web dari
 * GET conversation sesudah stream selesai.
 */
export async function streamChat(
	body: {
		conversation_id: string | null;
		model: string;
		messages: ChatMessage[];
		attachments?: string[];
		/** Locale client (id/en/ja/ko/zh/es) — teks balasan/error jalur media. */
		locale?: string;
		/** Tamu ephemeral: id sesi chat ini (lihat newEphemeralSessionId). */
		ephemeral_session_id?: string;
		/** Tamu ephemeral: thread upstream dari turn sebelumnya. */
		upstream_thread_id?: string;
	},
	cb: StreamCallbacks,
	fallbackNonStream = true
): Promise<void> {
	// Auth lewat cookie HttpOnly (credentials: 'include') — tanpa
	// header Authorization. Tamu tetap dikenali lewat X-Device-Id.
	const headers: Record<string, string> = { 'Content-Type': 'application/json' };
	headers['X-Device-Id'] = getDeviceId();

	const doStream = async (): Promise<Response> => {
		return fetch(`${API_BASE}/api/chat`, {
			method: 'POST',
			headers,
			credentials: 'include',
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
		reqBody: {
			conversation_id: string | null;
			model: string;
			messages: ChatMessage[];
			attachments?: string[];
			locale?: string;
			ephemeral_session_id?: string;
			upstream_thread_id?: string;
		} = body
	): Promise<boolean> => {
		try {
			const data = await apiFetch<{
				choices: { message: { content: string } }[];
				conversation_id?: string;
				upstream_thread_id?: string;
			}>('/api/chat', { method: 'POST', body: { ...reqBody, stream: false } });
			if (data.conversation_id && cb.onMeta) cb.onMeta(data.conversation_id);
			if (data.upstream_thread_id && cb.onThreadId) cb.onThreadId(data.upstream_thread_id);
			const content = data.choices?.[0]?.message?.content ?? '';
			if (content && cb.onToken) cb.onToken(content);
			return content.length > 0;
		} catch {
			return false;
		}
	};

	let res = await doStream();
	if (res.status === 401 && (await refreshAccessToken())) {
		res = await doStream();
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
		// Lampiran sudah diklaim pesan di conversation yatim (metaId):
		// coba-ulang non-stream akan 400 ("sudah dipakai") dan menghapus
		// conversation yatim akan menghilangkan pesan lampiran user.
		// Biarkan pesan tersimpan; user bisa "Buat ulang" (teks saja).
		if (body.attachments?.length) return;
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
						} else if (currentEvent === 'thread') {
							// Tamu ephemeral: simpan thread untuk turn berikut.
							if (typeof json.upstream_thread_id === 'string' && cb.onThreadId) {
								cb.onThreadId(json.upstream_thread_id);
							}
						} else if (currentEvent === 'media_progress') {
							// Jalur media (v1): progres generate, bukan token teks.
							const kind = json.kind === 'video' ? 'video' : 'image';
							const progress =
								typeof json.progress === 'number' ? json.progress : null;
							if (cb.onMediaProgress) cb.onMediaProgress({ kind, progress });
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
// Lampiran (foto/video/file) — POST /api/uploads (multipart)
// ---------------------------------------------------------------------------

/** Batas ukuran client (sama seperti server) — dicek sebelum upload. */
export const ATTACH_LIMITS = {
	image: 10 * 1024 * 1024,
	video: 100 * 1024 * 1024,
	file: 25 * 1024 * 1024
} as const;
export const MAX_ATTACHMENTS = 5;

export function formatFileSize(bytes: number): string {
	if (bytes < 1024) return `${bytes} B`;
	if (bytes < 1024 * 1024) return `${trim1(bytes / 1024)} KB`;
	return `${trim1(bytes / (1024 * 1024))} MB`;
}

function trim1(v: number): string {
	return v.toFixed(1).replace(/\.0$/, '').replace('.', ',');
}

/**
 * URL tampil/unduh lampiran. Tamu: tambah `?device=` — elemen
 * <img>/<video> tidak bisa mengirim header X-Device-Id.
 */
export function attachmentSrc(att: Attachment): string {
	const base = `${API_BASE}${att.url}`;
	if (isLoggedIn()) return base;
	const sep = att.url.includes('?') ? '&' : '?';
	return `${base}${sep}device=${encodeURIComponent(getDeviceId())}`;
}

/**
 * Unggah satu file (multipart). Pakai XHR supaya ada progres upload
 * (fetch tidak memberi progres kirim). 401 -> refresh sekali lalu ulang.
 */
export function uploadAttachment(
	file: File,
	onProgress?: (pct: number) => void
): Promise<Attachment> {
	const doUpload = (): Promise<Attachment> =>
		new Promise((resolve, reject) => {
			const form = new FormData();
			form.append('file', file);
			const xhr = new XMLHttpRequest();
			xhr.open('POST', `${API_BASE}/api/uploads`, true);
			xhr.withCredentials = true;
			xhr.setRequestHeader('X-Device-Id', getDeviceId());
			if (onProgress && xhr.upload) {
				xhr.upload.onprogress = (e) => {
					if (e.lengthComputable) onProgress(Math.round((e.loaded / e.total) * 100));
				};
			}
			xhr.onload = () => {
				if (xhr.status >= 200 && xhr.status < 300) {
					try {
						resolve(JSON.parse(xhr.responseText) as Attachment);
					} catch {
						reject(new ApiError(xhr.status, 'request_failed', `HTTP ${xhr.status}`));
					}
					return;
				}
				let message = `HTTP ${xhr.status}`;
				try {
					const data = JSON.parse(xhr.responseText);
					if (data?.error?.message) message = data.error.message;
				} catch {
					/* abaikan */
				}
				reject(new ApiError(xhr.status, 'request_failed', message));
			};
			xhr.onerror = () =>
				reject(new ApiError(0, 'request_failed', 'Gagal mengunggah file.'));
			xhr.send(form);
		});
	return doUpload().catch(async (err) => {
		if (err instanceof ApiError && err.status === 401 && (await refreshAccessToken())) {
			return doUpload();
		}
		throw err;
	});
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
	plan_slug: string;
	status: string;
	checkout_url: string | null;
	qr_url: string | null;
	va_number: string | null;
	expires_at: string | null;
}

export async function createPayment(plan: string, channel: string): Promise<PaymentCreateResult> {
	return apiFetch('/api/payments/create', {
		method: 'POST',
		body: { plan, channel }
	});
}

export async function getPayment(id: string): Promise<Payment> {
	// Backend mengembalikan baris payment langsung (bukan {payment}).
	return apiFetch(`/api/payments/${id}`);
}

export async function checkPayment(id: string): Promise<{
	payment_id: string;
	reference: string;
	status: string;
	gateway_status?: string;
	activated?: boolean;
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
