<script lang="ts">
	// Shell chat ala ChatGPT: sidebar (full 260px / rail 48px / drawer mobile),
	// top bar tenang, kolom tengah max-w-3xl, composer pil, pesan user bubble
	// kanan, balasan asisten teks polos + markdown dasar + baris aksi.
	// Logika chat/auth/API TIDAK diubah — hanya tampilan.
	import { goto } from '$app/navigation';
	import { onDestroy, onMount } from 'svelte';
	import {
		ApiError,
		ATTACH_LIMITS,
		attachmentSrc,
		authUser,
		deleteConversation,
		formatFileSize,
		getConversation,
		getModels,
		getStoredUser,
		getUsage,
		isLoggedIn,
		listConversations,
		logout,
		MAX_ATTACHMENTS,
		streamChat,
		uploadAttachment,
		type Attachment,
		type ChatMessage,
		type Conversation,
		type Model,
		type Usage
	} from '$lib/api';
	import { dict, lang, LOCALES } from '$lib/i18n';
	import Markdown from '$lib/Markdown.svelte';
	import { getProfile } from '$lib/profile';
	import { openLoginModal } from '$lib/ui';

	interface Props {
		id?: string | null;
	}
	let { id = null }: Props = $props();

	let conversations = $state<Conversation[]>([]);
	let messages = $state<ChatMessage[]>([]);
	let conversationId = $state<string | null>(null);
	let input = $state('');
	let streaming = $state(false);
	/** Progres generate media (v1) selama streaming — null = chat teks biasa. */
	let mediaProgress = $state<{ kind: 'image' | 'video'; progress: number | null } | null>(null);
	let loading = $state(false);
	let error = $state('');
	let usage = $state<Usage | null>(null);
	let models = $state<Model[]>([]);
	let model = $state('muse-spark');

	let sidebarOpen = $state(true);
	let searchQuery = $state('');
	let searchInput: HTMLInputElement | undefined = $state();
	let scrollBox: HTMLDivElement | undefined = $state();
	let textarea: HTMLTextAreaElement | undefined = $state();

	let greeting = $state('');
	let openMenu = $state<
		'model' | 'title' | 'profile' | 'attach' | 'more' | 'item' | null
	>(null);
	let menuItemId = $state<string | null>(null);
	let capOpen = $state(false);
	let pinnedIds = $state<string[]>(loadPinned());
	let feedback = $state<Record<string, 'good' | 'bad'>>(loadFeedback());
	let dismissed = $state<string[]>(loadDismissed());
	let copiedIndex = $state<number | null>(null);
	let copiedLink = $state(false);
	let readingIndex = $state<number | null>(null);

	// --- Lampiran (foto/video/file) ---
	interface PendingAttachment {
		key: string;
		file: File;
		name: string;
		kind: 'image' | 'video' | 'file';
		size: number;
		status: 'uploading' | 'ready' | 'error';
		progress: number;
		serverId: string | null;
		serverUrl: string | null;
		/** Pratinjau lokal (object URL) — dipakai sebelum URL server ada. */
		previewUrl: string | null;
	}
	let pending = $state<PendingAttachment[]>([]);
	let photoInput: HTMLInputElement | undefined = $state();
	let videoInput: HTMLInputElement | undefined = $state();
	let fileInput: HTMLInputElement | undefined = $state();
	let lightbox = $state<Attachment | null>(null);
	let lightboxEl: HTMLDivElement | undefined = $state();
	let readyAttachments = $derived(pending.filter((p) => p.status === 'ready'));

	// Saat lightbox terbuka, pindahkan fokus ke dalamnya supaya Escape
	// (dan Enter/Spasi) dari keyboard menutupnya.
	$effect(() => {
		if (lightbox && lightboxEl) lightboxEl.focus();
	});

	function kindForFile(file: File): 'image' | 'video' | 'file' {
		if (file.type.startsWith('image/')) return 'image';
		if (file.type.startsWith('video/')) return 'video';
		return 'file';
	}

	function attachLimit(kind: 'image' | 'video' | 'file'): number {
		return ATTACH_LIMITS[kind];
	}

	function pickFiles(kind: 'photo' | 'video' | 'file') {
		closeAllMenus();
		if (kind === 'photo') photoInput?.click();
		else if (kind === 'video') videoInput?.click();
		else fileInput?.click();
	}

	async function onFilesSelected(files: FileList | null) {
		if (!files || files.length === 0) return;
		for (const file of Array.from(files)) {
			if (pending.length >= MAX_ATTACHMENTS) {
				error = $dict.chat.attachTooMany;
				break;
			}
			const kind = kindForFile(file);
			const limit = attachLimit(kind);
			if (file.size > limit) {
				error = $dict.chat.attachTooBig(formatFileSize(limit));
				continue;
			}
			const key = `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
			const item: PendingAttachment = {
				key,
				file,
				name: file.name,
				kind,
				size: file.size,
				status: 'uploading',
				progress: 0,
				serverId: null,
				serverUrl: null,
				previewUrl:
					kind === 'file' ? null : URL.createObjectURL(file)
			};
			pending = [...pending, item];
			try {
				const att = await uploadAttachment(file, (pct) => {
					pending = pending.map((p) => (p.key === key ? { ...p, progress: pct } : p));
				});
				pending = pending.map((p) =>
					p.key === key
						? { ...p, status: 'ready', progress: 100, serverId: att.id, serverUrl: att.url }
						: p
				);
			} catch {
				pending = pending.map((p) => (p.key === key ? { ...p, status: 'error' } : p));
				error = $dict.chat.attachFailed;
			}
		}
	}

	function removePending(key: string) {
		const item = pending.find((p) => p.key === key);
		if (item?.previewUrl) URL.revokeObjectURL(item.previewUrl);
		pending = pending.filter((p) => p.key !== key);
	}

	function lsGet(key: string): string | null {
		try {
			return localStorage.getItem(key);
		} catch {
			return null;
		}
	}
	function loadPinned(): string[] {
		try {
			const raw = lsGet('aisenpai-pinned');
			const arr = raw ? (JSON.parse(raw) as unknown) : [];
			return Array.isArray(arr) ? arr.filter((x) => typeof x === 'string') : [];
		} catch {
			return [];
		}
	}
	function loadFeedback(): Record<string, 'good' | 'bad'> {
		try {
			const raw = lsGet('aisenpai-feedback');
			return raw ? (JSON.parse(raw) as Record<string, 'good' | 'bad'>) : {};
		} catch {
			return {};
		}
	}
	function loadDismissed(): string[] {
		try {
			const raw = lsGet('aisenpai-dismissed-suggestions');
			const arr = raw ? (JSON.parse(raw) as unknown) : [];
			return Array.isArray(arr) ? arr.filter((x) => typeof x === 'string') : [];
		} catch {
			return [];
		}
	}
	function savePinned() {
		try {
			localStorage.setItem('aisenpai-pinned', JSON.stringify(pinnedIds));
		} catch {
			/* abaikan */
		}
	}
	function saveFeedback() {
		try {
			localStorage.setItem('aisenpai-feedback', JSON.stringify(feedback));
		} catch {
			/* abaikan */
		}
	}
	function saveDismissed() {
		try {
			localStorage.setItem('aisenpai-dismissed-suggestions', JSON.stringify(dismissed));
		} catch {
			/* abaikan */
		}
	}

	function isMobile(): boolean {
		return typeof window !== 'undefined' && window.matchMedia('(max-width: 767px)').matches;
	}

	// Tamu boleh chat tanpa login (limit server: 5 conversation baru / 30 mnt).
	$effect(() => {
		if (scrollBox) {
			scrollBox.scrollTop = scrollBox.scrollHeight;
		}
	});

	function pickGreeting() {
		const user = getStoredUser();
		if (!user) {
			greeting = $dict.chat.greetingGuest;
			return;
		}
		const nickname = getProfile().nickname.trim();
		if (nickname && Math.random() < 0.5) {
			greeting = $dict.chat.greetingHello(nickname);
		} else {
			greeting = $dict.chat.greetingReady;
		}
	}

	async function refreshList() {
		try {
			conversations = await listConversations();
		} catch {
			/* sidebar tetap kosong bila gagal — chat tetap bisa dipakai */
		}
	}

	async function refreshUsage() {
		if (!isLoggedIn()) {
			usage = null;
			return;
		}
		try {
			usage = await getUsage();
		} catch {
			usage = null;
		}
	}

	async function loadConversation(cid: string) {
		loading = true;
		error = '';
		try {
			const data = await getConversation(cid);
			messages = data.messages;
			conversationId = cid;
		} catch (e) {
			error = e instanceof ApiError ? e.message : $dict.chat.loadError;
			messages = [];
		} finally {
			loading = false;
		}
	}

	/** Muat ulang conversation aktif TANPA indikator loading — dipakai
		sesudah stream media selesai, supaya lampiran hasil generate
		(gambar/video asisten) muncul di galeri. Gagal muat = biarkan
		tampilan lokal (teks balasan sudah tampil); jangan hapus pesan. */
	async function refreshCurrentConversation() {
		if (!conversationId) return;
		try {
			const data = await getConversation(conversationId);
			messages = data.messages;
		} catch {
			/* abaikan — tampilan lokal tetap */
		}
	}

	onMount(async () => {
		conversationId = id;
		sidebarOpen = !isMobile();
		pickGreeting();
		try {
			models = await getModels();
			if (!models.some((m) => m.id === 'muse-spark')) {
				models = [{ id: 'muse-spark', object: 'model', status: 'available' }, ...models];
			}
		} catch {
			models = [{ id: 'muse-spark', object: 'model', status: 'available' }];
		}
		await Promise.all([refreshList(), refreshUsage()]);
		if (id) await loadConversation(id);
	});

	onDestroy(() => {
		if (typeof window !== 'undefined' && 'speechSynthesis' in window) {
			window.speechSynthesis.cancel();
		}
	});

	function closeAllMenus() {
		openMenu = null;
		menuItemId = null;
	}

	function toggleMenu(name: NonNullable<typeof openMenu>) {
		openMenu = openMenu === name ? null : name;
		if (name !== 'item') menuItemId = null;
	}

	function newChat() {
		conversationId = null;
		messages = [];
		error = '';
		input = '';
		capOpen = false;
		closeAllMenus();
		if (isMobile()) sidebarOpen = false;
		goto('/chat', { replaceState: true });
		textarea?.focus();
	}

	async function openConversation(c: Conversation) {
		closeAllMenus();
		if (isMobile()) sidebarOpen = false;
		goto(`/chat/${c.id}`);
		await loadConversation(c.id);
	}

	async function handleDelete(c: Conversation) {
		closeAllMenus();
		if (!confirm($dict.sidebar.deleteConfirm(c.title ?? $dict.sidebar.untitled))) return;
		try {
			await deleteConversation(c.id);
			conversations = conversations.filter((x) => x.id !== c.id);
			pinnedIds = pinnedIds.filter((x) => x !== c.id);
			savePinned();
			if (conversationId === c.id) newChat();
		} catch (err) {
			error = err instanceof ApiError ? err.message : $dict.chat.deleteError;
		}
	}

	function togglePin(c: Conversation) {
		closeAllMenus();
		if (pinnedIds.includes(c.id)) pinnedIds = pinnedIds.filter((x) => x !== c.id);
		else pinnedIds = [c.id, ...pinnedIds];
		savePinned();
	}

	async function copyText(text: string): Promise<boolean> {
		try {
			await navigator.clipboard.writeText(text);
			return true;
		} catch {
			return false;
		}
	}

	async function copyConversationLink(c: Conversation) {
		closeAllMenus();
		const url = `${window.location.origin}/chat/${c.id}`;
		if (await copyText(url)) {
			copiedLink = true;
			setTimeout(() => (copiedLink = false), 2000);
		}
	}

	function modelName(m: Model): string {
		return m.id === 'muse-spark' ? 'Muse Spark' : m.id;
	}

	function startOfDay(d: Date): Date {
		const x = new Date(d);
		x.setHours(0, 0, 0, 0);
		return x;
	}
	function groupKey(dateStr: string): 'today' | 'yesterday' | 'week' | 'older' {
		const day = startOfDay(new Date(dateStr)).getTime();
		const today = startOfDay(new Date()).getTime();
		const diff = Math.round((today - day) / 86400000);
		if (diff <= 0) return 'today';
		if (diff === 1) return 'yesterday';
		if (diff <= 7) return 'week';
		return 'older';
	}

	// Riwayat: "Terbaru" saja bila masih sedikit; grup tanggal bila sudah banyak.
	let grouped = $derived.by(() => {
		const q = searchQuery.trim().toLowerCase();
		const sorted = [...conversations].sort(
			(a, b) => +new Date(b.updated_at) - +new Date(a.updated_at)
		);
		const list = q
			? sorted.filter((c) => (c.title ?? '').toLowerCase().includes(q))
			: sorted;
		const pinned = list.filter((c) => pinnedIds.includes(c.id));
		const rest = list.filter((c) => !pinnedIds.includes(c.id));
		const groups: { label: string; items: Conversation[] }[] = [];
		if (pinned.length) groups.push({ label: $dict.sidebar.pinned, items: pinned });
		if (q || rest.length <= 15) {
			if (rest.length) groups.push({ label: $dict.sidebar.recent, items: rest });
		} else {
			const buckets: Record<'today' | 'yesterday' | 'week' | 'older', Conversation[]> = {
				today: [],
				yesterday: [],
				week: [],
				older: []
			};
			for (const c of rest) buckets[groupKey(c.updated_at)].push(c);
			const labels = {
				today: $dict.sidebar.today,
				yesterday: $dict.sidebar.yesterday,
				week: $dict.sidebar.last7days,
				older: $dict.sidebar.older
			} as const;
			for (const k of ['today', 'yesterday', 'week', 'older'] as const) {
				if (buckets[k].length) groups.push({ label: labels[k], items: buckets[k] });
			}
		}
		return groups;
	});

	let currentConversation = $derived(
		conversations.find((c) => c.id === conversationId) ?? null
	);
	let currentTitle = $derived(
		currentConversation?.title ?? $dict.sidebar.untitled
	);
	let visibleSuggestions = $derived(
		$dict.chat.suggestions.filter((s) => !dismissed.includes(s))
	);

	function autoresize() {
		if (!textarea) return;
		textarea.style.height = 'auto';
		textarea.style.height = Math.min(textarea.scrollHeight, 200) + 'px';
	}

	async function sendInternal(
		text: string,
		attachmentIds: string[] = [],
		localAttachments: Attachment[] = []
	) {
		if ((!text && attachmentIds.length === 0) || streaming) return;
		if (text.length > 4000 && (!usage || usage.role === 'free')) {
			error = $dict.chat.freeLimitError;
			return;
		}
		error = '';
		messages = [...messages, { role: 'user', content: text, attachments: localAttachments }];
		const assistantIndex = messages.length;
		messages = [...messages, { role: 'assistant', content: '' }];
		streaming = true;
		mediaProgress = null;
		await streamChat(
			{
				conversation_id: conversationId,
				model,
				messages: [{ role: 'user', content: text }],
				attachments: attachmentIds.length ? attachmentIds : undefined,
				locale: $lang
			},
			{
				onMeta: (cid) => {
					conversationId = cid;
					// JANGAN goto() di tengah streaming: navigasi SvelteKit
					// akan me-remount komponen dan token yang mengalir jadi
					// hilang. Ubah URL saja tanpa navigasi.
					if (typeof window !== 'undefined') {
						window.history.replaceState(null, '', `/chat/${cid}`);
					}
					refreshList();
				},
				onToken: (token) => {
					messages = messages.map((m, i) =>
						i === assistantIndex ? { ...m, content: m.content + token } : m
					);
				},
				onMediaProgress: (info) => {
					mediaProgress = info;
				},
				onDone: async () => {
					streaming = false;
					// Jalur media: lampiran hasil generate baru ada di
					// server — muat ulang supaya galeri asisten tampil.
					if (mediaProgress) {
						mediaProgress = null;
						await refreshCurrentConversation();
					}
					refreshList();
					refreshUsage();
				},
				onError: (err) => {
					streaming = false;
					mediaProgress = null;
					const msg = err instanceof ApiError ? err.message : err.message;
					// Bila jawaban sudah mengalir sebagian, biarkan; kalau belum ada, hapus balon kosong.
					if (!messages[assistantIndex]?.content) {
						messages = messages.filter((_, i) => i !== assistantIndex);
					}
					error =
						err instanceof ApiError && err.status === 429
							? `${msg}${$dict.chat.rateLimitHint}`
							: msg;
					refreshUsage();
				}
			}
		);
	}

	async function send() {
		const text = input.trim();
		if ((!text && readyAttachments.length === 0) || streaming) return;
		const atts = readyAttachments;
		const ids = atts
			.map((a) => a.serverId)
			.filter((x): x is string => x !== null);
		const local: Attachment[] = atts.map((a) => ({
			id: a.serverId ?? a.key,
			filename: a.name,
			mime: a.file.type || 'application/octet-stream',
			size: a.size,
			kind: a.kind,
			url: a.serverUrl ?? ''
		}));
		// Bersihkan chip + bebaskan pratinjau lokal (URL server dipakai sesudahnya).
		for (const a of atts) if (a.previewUrl) URL.revokeObjectURL(a.previewUrl);
		pending = pending.filter((p) => p.status !== 'ready');
		input = '';
		autoresize();
		await sendInternal(text, ids, local);
	}

	async function sendPrompt(prompt: string) {
		closeAllMenus();
		await sendInternal(prompt);
	}

	async function regenerate() {
		if (streaming) return;
		let lastUser = -1;
		for (let i = messages.length - 1; i >= 0; i--) {
			if (messages[i].role === 'user') {
				lastUser = i;
				break;
			}
		}
		if (lastUser < 0) return;
		const text = messages[lastUser].content;
		messages = messages.slice(0, lastUser + 1);
		await sendInternal(text);
	}

	async function copyMessage(i: number, text: string) {
		if (await copyText(text)) {
			copiedIndex = i;
			setTimeout(() => {
				if (copiedIndex === i) copiedIndex = null;
			}, 2000);
		}
	}

	async function shareMessage(i: number, text: string) {
		if (typeof navigator !== 'undefined' && 'share' in navigator) {
			try {
				await navigator.share({ text });
				return;
			} catch {
				/* batal / tidak didukung — fallback salin tautan */
			}
		}
		if (conversationId) {
			if (await copyText(`${window.location.origin}/chat/${conversationId}`)) {
				copiedIndex = i;
				setTimeout(() => {
					if (copiedIndex === i) copiedIndex = null;
				}, 2000);
			}
		}
	}

	function setFeedback(i: number, value: 'good' | 'bad') {
		const key = `${conversationId ?? 'new'}:${i}`;
		if (feedback[key] === value) {
			const next = { ...feedback };
			delete next[key];
			feedback = next;
		} else {
			feedback = { ...feedback, [key]: value };
		}
		saveFeedback();
	}

	function toggleReadAloud(i: number, text: string) {
		if (typeof window === 'undefined' || !('speechSynthesis' in window)) return;
		if (readingIndex === i) {
			window.speechSynthesis.cancel();
			readingIndex = null;
			return;
		}
		window.speechSynthesis.cancel();
		const u = new SpeechSynthesisUtterance(text);
		u.lang = LOCALES[$lang];
		u.onend = () => {
			if (readingIndex === i) readingIndex = null;
		};
		window.speechSynthesis.speak(u);
		readingIndex = i;
	}

	async function handleLogout() {
		closeAllMenus();
		await logout();
		goto('/');
	}

	function dismissSuggestion(s: string) {
		dismissed = [...dismissed, s];
		saveDismissed();
	}

	function planLabel(role: string): string {
		if (role === 'vip') return $dict.sidebar.planVip;
		if (role === 'admin') return $dict.sidebar.planAdmin;
		return $dict.sidebar.planFree;
	}

	function avatarInitial(email: string | undefined): string {
		return (email?.trim()?.[0] ?? 'A').toUpperCase();
	}
</script>

<svelte:head>
	<title>{conversationId ? 'Chat' : 'Chat Baru'} — AiSenpai</title>
</svelte:head>

{#snippet composerZone()}
	<div class="composer-zone">
		{#if pending.length}
			<div class="pending-chips">
				{#each pending as p (p.key)}
					<div class="chip" class:chip-error={p.status === 'error'}>
						{#if p.kind === 'image' && p.previewUrl}
							<img class="chip-thumb" src={p.previewUrl} alt={p.name} />
						{:else if p.kind === 'video' && p.previewUrl}
							<video class="chip-thumb" src={p.previewUrl} muted playsinline>
								<track kind="captions" />
							</video>
						{:else}
							<span class="chip-file-icon" aria-hidden="true">
								<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" /><path d="M14 2v6h6" /></svg>
							</span>
						{/if}
						<span class="chip-meta">
							<span class="chip-name">{p.name}</span>
							<span class="chip-size">
								{p.status === 'uploading'
									? `${$dict.chat.attachUploading} ${p.progress}%`
									: p.status === 'error'
										? $dict.chat.attachFailed
										: formatFileSize(p.size)}
							</span>
						</span>
						{#if p.status === 'uploading'}
							<span class="chip-progress" style="width: {p.progress}%"></span>
						{/if}
						<button
							type="button"
							class="chip-remove"
							aria-label={$dict.chat.attachRemove}
							title={$dict.chat.attachRemove}
							onclick={() => removePending(p.key)}
						>
							×
						</button>
					</div>
				{/each}
			</div>
		{/if}
		<form
			class="composer"
			onsubmit={(e) => {
				e.preventDefault();
				send();
			}}
		>
			<div class="attach-wrap">
				<button
					type="button"
					class="icon-btn attach-btn"
					aria-label={$dict.chat.attach}
					title={$dict.chat.attach}
					onclick={() => toggleMenu('attach')}
				>
					<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 5v14M5 12h14" /></svg>
				</button>
				{#if openMenu === 'attach'}
					<div class="popover attach-pop" role="menu">
						<button type="button" class="attach-item" onclick={() => pickFiles('photo')}>
							<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M23 19a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4l2-3h6l2 3h4a2 2 0 0 1 2 2z" /><circle cx="12" cy="13" r="4" /></svg>
							<span>{$dict.chat.attachPhoto}</span>
						</button>
						<button type="button" class="attach-item" onclick={() => pickFiles('video')}>
							<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="23 7 16 12 23 17 23 7" /><rect x="1" y="5" width="15" height="14" rx="2" /></svg>
							<span>{$dict.chat.attachVideo}</span>
						</button>
						<button type="button" class="attach-item" onclick={() => pickFiles('file')}>
							<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" /><path d="M14 2v6h6" /></svg>
							<span>{$dict.chat.attachFile}</span>
						</button>
					</div>
				{/if}
				<input
					bind:this={photoInput}
					type="file"
					accept="image/*"
					capture="environment"
					hidden
					onchange={(e) => {
						onFilesSelected(e.currentTarget.files);
						e.currentTarget.value = '';
					}}
				/>
				<input
					bind:this={videoInput}
					type="file"
					accept="video/*"
					hidden
					onchange={(e) => {
						onFilesSelected(e.currentTarget.files);
						e.currentTarget.value = '';
					}}
				/>
				<input
					bind:this={fileInput}
					type="file"
					hidden
					onchange={(e) => {
						onFilesSelected(e.currentTarget.files);
						e.currentTarget.value = '';
					}}
				/>
			</div>
			<textarea
				bind:this={textarea}
				bind:value={input}
				rows="1"
				placeholder={$dict.chat.placeholder}
				aria-label={$dict.chat.placeholder}
				oninput={autoresize}
				onkeydown={(e) => {
					if (e.key === 'Enter' && !e.shiftKey) {
						e.preventDefault();
						send();
					}
				}}
			></textarea>
			<button
				class="send-btn"
				class:idle={!input.trim() && readyAttachments.length === 0}
				type="submit"
				disabled={streaming || (!input.trim() && readyAttachments.length === 0)}
				aria-label={$dict.chat.send}
				title={$dict.chat.send}
			>
				<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19V5M5 12l7-7 7 7" /></svg>
			</button>
		</form>
		<p class="footer">
			{$dict.chat.footerAgree}
			<a href="/ketentuan">{$dict.chat.footerTerms}</a> · <a href="/privasi">{$dict.chat.footerPrivacy}</a> · <a href="/docs/api">API</a>
			· {$dict.chat.tokenNote}
		</p>
	</div>
{/snippet}

{#snippet attGallery(atts: Attachment[])}
{#if atts?.length}
									<div class="att-gallery">
										{#each atts as att (att.id)}
											{#if att.kind === 'image'}
												<button
													type="button"
													class="att-img-btn"
													aria-label={$dict.chat.attachViewFull}
													title={att.filename}
													onclick={() => (lightbox = att)}
												>
													<img
														class="att-img"
														src={attachmentSrc(att)}
														alt={att.filename}
														loading="lazy"
													/>
												</button>
											{:else if att.kind === 'video'}
												<video
													class="att-video"
													src={attachmentSrc(att)}
													controls
													preload="metadata"
													playsinline
												>
													<!-- Video unggahan user tidak punya caption. -->
													<track kind="captions" />
												</video>
											{:else}
												<a
													class="att-file"
													href={attachmentSrc(att)}
													download={att.filename}
													title={att.filename}
												>
													<span class="att-file-icon" aria-hidden="true">
														<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" /><path d="M14 2v6h6" /></svg>
													</span>
													<span class="att-file-meta">
														<span class="att-file-name">{att.filename}</span>
														<span class="att-file-size">
															{formatFileSize(att.size)} · {$dict.chat.attachDownload}
														</span>
													</span>
												</a>
											{/if}
										{/each}
									</div>
								{/if}
{/snippet}

<div class="chat-shell">
	{#if sidebarOpen && isMobile()}
		<button class="backdrop" aria-label={$dict.common.close} onclick={() => (sidebarOpen = false)}></button>
	{/if}
	{#if openMenu}
		<button class="menu-backdrop" aria-label={$dict.common.close} onclick={closeAllMenus}></button>
	{/if}

	<aside class="sidebar" class:rail={!sidebarOpen} class:open={sidebarOpen}>
		<div class="side-top">
			<a class="wordmark" href="/" aria-label="AiSenpai">AiSenpai</a>
			<button
				class="icon-btn side-icon"
				aria-label={$dict.sidebar.searchChat}
				title={$dict.sidebar.searchChat}
				onclick={() => {
					sidebarOpen = true;
					setTimeout(() => searchInput?.focus(), 50);
				}}
			>
				<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="8" /><path d="m21 21-4.3-4.3" /></svg>
			</button>
			<button
				class="icon-btn side-icon hide-btn"
				aria-label={$dict.chat.hideSidebar}
				title={$dict.chat.hideSidebar}
				onclick={() => (sidebarOpen = false)}
			>
				<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2" /><path d="M9 3v18" /></svg>
			</button>
		</div>
		<button
			class="icon-btn rail-expand"
			aria-label={$dict.chat.showSidebar}
			title={$dict.chat.showSidebar}
			onclick={() => (sidebarOpen = true)}
		>
			<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2" /><path d="M9 3v18" /></svg>
		</button>

		<button class="side-item new-chat" onclick={newChat}>
			<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17 3a2.83 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5L17 3z" /></svg>
			<span class="side-label">{$dict.sidebar.newChat}</span>
		</button>

		<div class="search-box">
			<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="11" cy="11" r="8" /><path d="m21 21-4.3-4.3" /></svg>
			<input
				bind:this={searchInput}
				type="text"
				bind:value={searchQuery}
				placeholder={$dict.sidebar.searchPlaceholder}
				aria-label={$dict.sidebar.searchChat}
			/>
		</div>

		<nav class="conv-list">
			{#each grouped as g (g.label)}
				<div class="group-label side-label">{g.label}</div>
				{#each g.items as c (c.id)}
					<div
						class="conv-item"
						class:active={c.id === conversationId}
						onclick={() => openConversation(c)}
						onkeydown={(e) => e.key === 'Enter' && openConversation(c)}
						role="button"
						tabindex="0"
					>
						<span class="conv-title">{c.title ?? $dict.sidebar.untitled}</span>
						<span class="conv-hover">
							<button
								class="mini-btn"
								aria-label={pinnedIds.includes(c.id)
									? $dict.chat.unpinChat
									: $dict.chat.pinChat}
								title={pinnedIds.includes(c.id)
									? $dict.chat.unpinChat
									: $dict.chat.pinChat}
								onclick={(e) => {
									e.stopPropagation();
									togglePin(c);
								}}
							>
								<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 4h6l1 7 3 3v2H5v-2l3-3 1-7z" /><path d="M12 16v5" /></svg>
							</button>
							<button
								class="mini-btn"
								aria-label={$dict.chat.chatActions}
								title={$dict.chat.chatActions}
								onclick={(e) => {
									e.stopPropagation();
									menuItemId = c.id;
									toggleMenu('item');
								}}
							>
								<svg viewBox="0 0 24 24" fill="currentColor"><circle cx="5" cy="12" r="1.8" /><circle cx="12" cy="12" r="1.8" /><circle cx="19" cy="12" r="1.8" /></svg>
							</button>
						</span>
						{#if openMenu === 'item' && menuItemId === c.id}
							<div class="popover item-pop">
								<button onclick={() => togglePin(c)}>
									{pinnedIds.includes(c.id) ? $dict.chat.unpinChat : $dict.chat.pinChat}
								</button>
								<button onclick={() => copyConversationLink(c)}>{$dict.chat.copyLink}</button>
								<button class="danger" onclick={() => handleDelete(c)}>{$dict.chat.deleteChat}</button>
							</div>
						{/if}
					</div>
				{/each}
			{:else}
				<p class="small muted side-label">
					{searchQuery ? $dict.sidebar.noSearchResult : $dict.sidebar.noChats}
				</p>
			{/each}
		</nav>

		<div class="side-bottom">
			{#if $authUser}
				{#if $authUser.role !== 'vip' && $authUser.role !== 'admin'}
					<a class="upgrade-pill" href="/premium">
						<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 12v10H4V12" /><path d="M2 7h20v5H2z" /><path d="M12 22V7" /><path d="M12 7H7.5a2.5 2.5 0 0 1 0-5C11 2 12 7 12 7z" /><path d="M12 7h4.5a2.5 2.5 0 0 0 0-5C13 2 12 7 12 7z" /></svg>
						<span class="side-label">{$dict.sidebar.upgradeCta}</span>
					</a>
				{/if}
				<div class="profile-wrap">
					<button class="profile-btn" onclick={() => toggleMenu('profile')}>
						<span class="avatar">{avatarInitial($authUser.email)}</span>
						<span class="profile-meta side-label">
							<span class="profile-name">{$authUser.email}</span>
							<span class="profile-plan muted">{planLabel($authUser.role)}</span>
						</span>
					</button>
					{#if openMenu === 'profile'}
						<div class="popover profile-pop">
							<div class="profile-head">
								<span class="avatar">{avatarInitial($authUser.email)}</span>
								<div>
									<div class="profile-name">{$authUser.email}</div>
									<div class="small muted">{planLabel($authUser.role)}</div>
								</div>
							</div>
							<button onclick={() => { closeAllMenus(); goto('/pengaturan'); }}>
								{$dict.common.settings}
							</button>
							<button class="link-blue" onclick={() => { closeAllMenus(); goto('/premium'); }}>
								<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 12v10H4V12" /><path d="M2 7h20v5H2z" /><path d="M12 22V7" /><path d="M12 7H7.5a2.5 2.5 0 0 1 0-5C11 2 12 7 12 7z" /><path d="M12 7h4.5a2.5 2.5 0 0 0 0-5C13 2 12 7 12 7z" /></svg>
								{$dict.sidebar.upgrade}
							</button>
							<button onclick={() => { closeAllMenus(); goto('/bantuan'); }}>
								{$dict.sidebar.help}
							</button>
							<button class="danger" onclick={handleLogout}>{$dict.common.logout}</button>
						</div>
					{/if}
				</div>
			{:else}
				<div class="promo-card side-label">
					<p class="promo-title">{$dict.sidebar.promoTitle}</p>
					<p class="small muted">{$dict.sidebar.promoText}</p>
					<button class="btn btn-sm promo-btn" onclick={openLoginModal}>{$dict.topbar.login}</button>
				</div>
				<div class="guest-links side-label">
					<button class="link-btn" onclick={openLoginModal}>{$dict.sidebar.signupFree}</button>
					<a class="link-btn" href="/pengaturan">{$dict.common.settings}</a>
				</div>
			{/if}
		</div>
	</aside>

	<section class="main">
		<header class="topbar">
			<button
				class="icon-btn"
				aria-label={sidebarOpen ? $dict.chat.hideSidebar : $dict.chat.showSidebar}
				title={sidebarOpen ? $dict.chat.hideSidebar : $dict.chat.showSidebar}
				onclick={() => (sidebarOpen = !sidebarOpen)}
			>
				<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2" /><path d="M9 3v18" /></svg>
			</button>

			{#if conversationId}
				<div class="title-wrap">
					<button class="title-btn" onclick={() => toggleMenu('title')}>
						<span class="title-text">{currentTitle}</span>
						<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6" /></svg>
					</button>
					{#if openMenu === 'title'}
						<div class="popover title-pop">
							<button onclick={() => currentConversation && copyConversationLink(currentConversation)}>
								{copiedLink ? $dict.chat.linkCopied : $dict.chat.copyLink}
							</button>
							<button
								class="danger"
								onclick={() => currentConversation && handleDelete(currentConversation)}
							>
								{$dict.chat.deleteChat}
							</button>
						</div>
					{/if}
				</div>
			{:else}
				<div class="model-wrap">
					<button class="model-btn" onclick={() => toggleMenu('model')}>
						<span>{modelName(models.find((m) => m.id === model) ?? models[0] ?? { id: model } as Model)}</span>
						<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6" /></svg>
					</button>
					{#if openMenu === 'model'}
						<div class="popover model-pop">
							{#each models as m (m.id)}
								<button
									class="model-item"
									disabled={m.status !== 'available'}
									onclick={() => {
										if (m.status === 'available') {
											model = m.id;
											closeAllMenus();
										}
									}}
								>
									<span>{modelName(m)}</span>
									{#if m.status !== 'available'}
										<span class="badge">{$dict.topbar.comingSoon}</span>
									{:else if m.id === model}
										<span aria-hidden="true">✓</span>
									{/if}
								</button>
							{/each}
						</div>
					{/if}
				</div>
			{/if}

			<div class="top-right">
				{#if !$authUser}
					<button class="btn btn-sm" onclick={openLoginModal}>{$dict.topbar.login}</button>
					<button class="btn btn-ghost btn-sm" onclick={openLoginModal}>{$dict.topbar.signupFree}</button>
				{:else if $authUser.role === 'free'}
					<a class="btn btn-ghost btn-sm" href="/premium">{$dict.topbar.upgrade}</a>
				{/if}
			</div>
		</header>

		<div class="messages" bind:this={scrollBox}>
			{#if loading}
				<p class="muted center-col">{$dict.common.loading}</p>
			{:else if messages.length === 0}
				<div class="empty">
					<h1>{greeting}</h1>
					{@render composerZone()}
					{#if visibleSuggestions.length > 0}
						<div class="suggestions">
							{#each visibleSuggestions as s (s)}
								<span class="sugg-pill">
									<button class="sugg-text" onclick={() => sendPrompt(s)}>{s}</button>
									<button
										class="sugg-x"
										aria-label={$dict.chat.dismissSuggestion}
										title={$dict.chat.dismissSuggestion}
										onclick={() => dismissSuggestion(s)}>×</button
									>
								</span>
							{/each}
							<button
								class="sugg-more"
								aria-label="…"
								onclick={() => toggleMenu('more')}
							>
								<svg viewBox="0 0 24 24" fill="currentColor"><circle cx="5" cy="12" r="1.8" /><circle cx="12" cy="12" r="1.8" /><circle cx="19" cy="12" r="1.8" /></svg>
							</button>
							{#if openMenu === 'more'}
								<div class="popover more-pop">
									{#each $dict.chat.moreSuggestions as s (s)}
										<button onclick={() => sendPrompt(s)}>{s}</button>
									{/each}
									<button onclick={() => { closeAllMenus(); capOpen = true; }}>
										{$dict.chat.capabilities}
									</button>
								</div>
							{/if}
						</div>
					{/if}
					{#if capOpen}
						<div class="caps-card">
							<div class="caps-head">
								<strong>{$dict.chat.capabilitiesTitle}</strong>
								<button class="icon-btn" aria-label={$dict.common.close} onclick={() => (capOpen = false)}>×</button>
							</div>
							<ul>
								<li><strong>{$dict.chat.cap1Title}</strong> — {$dict.chat.cap1Desc}</li>
								<li><strong>{$dict.chat.cap2Title}</strong> — {$dict.chat.cap2Desc}</li>
								<li><strong>{$dict.chat.cap3Title}</strong> — {$dict.chat.cap3Desc}</li>
							</ul>
						</div>
					{/if}
				</div>
			{:else}
				<div class="msg-col">
					{#each messages as m, i (i)}
						{#if m.role === 'user'}
							<div class="msg user">
															{@render attGallery(m.attachments ?? [])}
								{#if m.content}
									<div class="msg-content">{m.content}</div>
								{/if}
							</div>
						{:else if m.content}
							<div class="msg assistant">
							{@render attGallery(m.attachments ?? [])}
								<div class="msg-content">
									<Markdown content={m.content} />
								</div>
								<div class="msg-actions">
									<button
										class="action-btn"
										title={$dict.chat.copyMessage}
										onclick={() => copyMessage(i, m.content)}
									>
										<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="13" height="13" rx="2" /><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" /></svg>
										<span>{copiedIndex === i ? $dict.common.copied : $dict.chat.copyMessage}</span>
									</button>
									<button
										class="action-btn"
										title={$dict.chat.share}
										onclick={() => shareMessage(i, m.content)}
									>
										<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="18" cy="5" r="3" /><circle cx="6" cy="12" r="3" /><circle cx="18" cy="19" r="3" /><path d="m8.59 13.51 6.83 3.98M15.41 6.51l-6.82 3.98" /></svg>
										<span>{$dict.chat.share}</span>
									</button>
									<button
										class="action-btn"
										class:active={feedback[`${conversationId ?? 'new'}:${i}`] === 'good'}
										title={$dict.chat.good}
										onclick={() => setFeedback(i, 'good')}
									>
										<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 9V5a3 3 0 0 0-3-3l-4 9v11h11.28a2 2 0 0 0 2-1.7l1.38-9a2 2 0 0 0-2-2.3z" /><path d="M7 22H4a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2h3" /></svg>
										<span>{$dict.chat.good}</span>
									</button>
									<button
										class="action-btn"
										class:active={feedback[`${conversationId ?? 'new'}:${i}`] === 'bad'}
										title={$dict.chat.bad}
										onclick={() => setFeedback(i, 'bad')}
									>
										<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10 15v4a3 3 0 0 0 3 3l4-9V2H6.72a2 2 0 0 0-2 1.7l-1.38 9a2 2 0 0 0 2 2.3z" /><path d="M17 2h3a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-3" /></svg>
										<span>{$dict.chat.bad}</span>
									</button>
									<button
										class="action-btn"
										title={readingIndex === i ? $dict.chat.stopReading : $dict.chat.readAloud}
										onclick={() => toggleReadAloud(i, m.content)}
									>
										<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5 6 9H2v6h4l5 4V5z" /><path d="M15.54 8.46a5 5 0 0 1 0 7.07" /></svg>
										<span>{readingIndex === i ? $dict.chat.stopReading : $dict.chat.readAloud}</span>
									</button>
									{#if i === messages.length - 1 && !streaming}
										<button
											class="action-btn"
											title={$dict.chat.regenerate}
											onclick={regenerate}
										>
											<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M23 4v6h-6" /><path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10" /></svg>
											<span>{$dict.chat.regenerate}</span>
										</button>
									{/if}
								</div>
							</div>
						{/if}
					{/each}
					{#if streaming}
						{#if mediaProgress}
							<div class="media-progress" role="status" aria-live="polite">
								<span class="typing-dots" aria-hidden="true"><span></span><span></span><span></span></span>
								<span class="typing-text">
									{mediaProgress.kind === 'image'
										? $dict.chat.generatingImage(mediaProgress.progress)
										: $dict.chat.generatingVideo(mediaProgress.progress)}
								</span>
								{#if mediaProgress.progress !== null}
									<span class="media-progress-bar" aria-hidden="true">
										<span
											style="width: {Math.min(100, Math.max(0, mediaProgress.progress))}%"
										></span>
									</span>
								{/if}
							</div>
						{:else}
							<div class="typing-indicator" role="status" aria-live="polite">
								<span class="typing-dots" aria-hidden="true"><span></span><span></span><span></span></span>
								<span class="typing-text">{$dict.chat.typing}</span>
							</div>
						{/if}
					{/if}
				</div>
			{/if}
		</div>

		{#if error}
			<p class="error msg-error">{error}</p>
		{/if}

		{#if messages.length > 0}
			{@render composerZone()}
		{/if}
	</section>

	{#if lightbox}
		<div
			bind:this={lightboxEl}
			class="lightbox"
			role="dialog"
			aria-label={lightbox.filename}
			tabindex="0"
			onclick={() => (lightbox = null)}
			onkeydown={(e) => {
				if (e.key === 'Escape' || e.key === 'Enter' || e.key === ' ') {
					e.preventDefault();
					lightbox = null;
				}
			}}
		>
			<img src={attachmentSrc(lightbox)} alt={lightbox.filename} />
			<span class="lightbox-caption">{lightbox.filename}</span>
			<button
				type="button"
				class="lightbox-close"
				aria-label={$dict.common.close}
				onclick={() => (lightbox = null)}
			>
				×
			</button>
		</div>
	{/if}
</div>

<style>
	.chat-shell {
		display: flex;
		height: 100dvh;
		position: relative;
		background: var(--bg);
	}
	.backdrop,
	.menu-backdrop {
		position: fixed;
		inset: 0;
		z-index: 30;
		background: rgba(0, 0, 0, 0.4);
		border: none;
		padding: 0;
	}
	.menu-backdrop {
		background: transparent;
		/* HARUS di bawah sidebar (z-index 35): sidebar membentuk stacking
		   context sendiri, jadi popover di dalamnya (z-index 50) tidak bisa
		   mengalahkan backdrop bila backdrop di atas 35 — semua tombol menu
		   sidebar (profil + "..." riwayat) jadi tidak bisa diklik. */
		z-index: 20;
	}

	/* ---------- Sidebar ---------- */
	.sidebar {
		width: 260px;
		flex-shrink: 0;
		/* Kaca: translusen + blur, di atas latar aplikasi. */
		background: var(--glass-sidebar);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border-right: 1px solid var(--glass-border);
		display: flex;
		flex-direction: column;
		padding: 0.75rem;
		gap: 0.5rem;
		overflow: hidden;
		z-index: 35;
	}
	.side-top {
		display: flex;
		align-items: center;
		gap: 0.25rem;
	}
	.wordmark {
		font-weight: 800;
		font-size: 1.15rem;
		color: var(--text);
		padding: 0.4rem 0.5rem;
		flex: 1;
		white-space: nowrap;
		overflow: hidden;
	}
	.wordmark:hover {
		text-decoration: none;
	}
	.rail-expand {
		display: none;
	}
	.side-item {
		display: flex;
		align-items: center;
		gap: 0.6rem;
		width: 100%;
		padding: 0.55rem 0.6rem;
		border-radius: 10px;
		font-size: 0.92rem;
		text-align: left;
		color: var(--text);
	}
	.side-item:hover {
		background: var(--sidebar-hover);
	}
	.side-item svg {
		width: 1.15rem;
		height: 1.15rem;
		flex-shrink: 0;
	}
	.new-chat {
		font-weight: 500;
	}
	.search-box {
		display: flex;
		align-items: center;
		gap: 0.5rem;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border: 1px solid var(--glass-border);
		border-radius: 999px;
		padding: 0.35rem 0.75rem;
	}
	.search-box svg {
		width: 1rem;
		height: 1rem;
		color: var(--muted);
		flex-shrink: 0;
	}
	.search-box input {
		border: none;
		background: transparent;
		padding: 0.2rem 0;
		font-size: 0.92rem;
		width: 100%;
	}
	.search-box input:focus {
		outline: none;
	}
	.conv-list {
		flex: 1;
		overflow-y: auto;
		display: flex;
		flex-direction: column;
		padding: 0.25rem 0;
	}
	.group-label {
		font-size: 0.78rem;
		font-weight: 600;
		color: var(--muted);
		padding: 0.75rem 0.6rem 0.3rem;
	}
	.conv-item {
		position: relative;
		display: flex;
		align-items: center;
		gap: 0.4rem;
		padding: 0.5rem 0.6rem;
		border-radius: 10px;
		cursor: pointer;
		font-size: 0.92rem;
	}
	.conv-item:hover {
		background: var(--sidebar-hover);
	}
	.conv-item.active {
		background: var(--sidebar-hover);
	}
	.conv-title {
		flex: 1;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
	}
	.conv-hover {
		display: none;
		align-items: center;
		gap: 0.1rem;
		flex-shrink: 0;
	}
	.conv-item:hover .conv-hover,
	.conv-item:focus-within .conv-hover {
		display: flex;
	}
	.mini-btn {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 1.6rem;
		height: 1.6rem;
		border-radius: 6px;
		color: var(--muted);
	}
	.mini-btn:hover {
		background: var(--surface);
		color: var(--text);
	}
	.mini-btn svg {
		width: 1rem;
		height: 1rem;
	}

	.side-bottom {
		display: flex;
		flex-direction: column;
		gap: 0.6rem;
		padding-top: 0.5rem;
		border-top: 1px solid var(--border);
	}
	.promo-card {
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border: 1px solid var(--glass-border);
		border-radius: 14px;
		padding: 0.85rem;
		box-shadow: var(--glass-shadow);
	}
	.promo-title {
		font-weight: 700;
		margin: 0 0 0.35rem;
		font-size: 0.95rem;
	}
	.promo-card p {
		margin: 0 0 0.7rem;
	}
	.promo-btn {
		width: 100%;
	}
	.guest-links {
		display: flex;
		gap: 1rem;
		justify-content: center;
	}
	.link-btn {
		color: var(--link);
		font-size: 0.9rem;
		padding: 0;
	}
	.link-btn:hover {
		text-decoration: underline;
	}
	.upgrade-pill {
		display: flex;
		align-items: center;
		justify-content: center;
		gap: 0.5rem;
		width: 100%;
		padding: 0.6rem 1rem;
		border-radius: 999px;
		background: var(--accent);
		color: var(--on-accent);
		font-weight: 600;
		font-size: 0.92rem;
	}
	.upgrade-pill:hover {
		opacity: 0.85;
		text-decoration: none;
	}
	.upgrade-pill svg {
		width: 1.05rem;
		height: 1.05rem;
	}
	.profile-wrap {
		position: relative;
	}
	.profile-btn {
		display: flex;
		align-items: center;
		gap: 0.6rem;
		width: 100%;
		padding: 0.45rem 0.5rem;
		border-radius: 10px;
		text-align: left;
	}
	.profile-btn:hover {
		background: var(--sidebar-hover);
	}
	.avatar {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 2rem;
		height: 2rem;
		border-radius: 999px;
		background: var(--avatar-bg);
		color: #fff;
		font-weight: 700;
		font-size: 0.9rem;
		flex-shrink: 0;
	}
	.profile-meta {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.profile-name {
		font-size: 0.9rem;
		font-weight: 600;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.profile-plan {
		font-size: 0.8rem;
	}

	/* ---------- Popover ---------- */
	.popover {
		position: absolute;
		z-index: 50;
		/* Kaca: menu/dropdown tetap terbaca — permukaan kuat + blur. */
		background: var(--glass-bg-strong);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border: 1px solid var(--glass-border);
		border-radius: 14px;
		box-shadow: var(--glass-shadow);
		padding: 0.4rem;
		min-width: 200px;
	}
	.popover button {
		display: flex;
		align-items: center;
		gap: 0.5rem;
		width: 100%;
		padding: 0.55rem 0.7rem;
		border-radius: 8px;
		font-size: 0.92rem;
		text-align: left;
	}
	.popover button:hover {
		background: var(--sidebar-hover);
	}
	.popover button.danger {
		color: var(--danger);
	}
	.popover button.link-blue {
		color: var(--link);
	}
	.popover button svg {
		width: 1rem;
		height: 1rem;
		flex-shrink: 0;
	}
	.profile-pop {
		bottom: calc(100% + 8px);
		left: 0;
		right: 0;
	}
	.profile-head {
		display: flex;
		align-items: center;
		gap: 0.6rem;
		padding: 0.5rem 0.7rem 0.7rem;
		border-bottom: 1px solid var(--border);
		margin-bottom: 0.4rem;
	}
	.profile-head > div {
		/* Wajib min-width: 0 supaya email panjang bisa terpotong ellipsis
		   (tanpa ini flex item tidak mau mengecil dan email keluar kotak). */
		min-width: 0;
	}
	.item-pop {
		top: calc(100% - 4px);
		right: 0;
		min-width: 180px;
	}
	.attach-pop {
		bottom: calc(100% + 8px);
		left: 0;
		min-width: 240px;
	}
	.model-pop,
	.title-pop {
		top: calc(100% + 6px);
		left: 0;
	}
	.more-pop {
		bottom: calc(100% + 8px);
		left: 50%;
		transform: translateX(-50%);
		min-width: 260px;
	}

	/* ---------- Main / topbar ---------- */
	.main {
		flex: 1;
		display: flex;
		flex-direction: column;
		min-width: 0;
		background: var(--bg);
	}
	.topbar {
		display: flex;
		align-items: center;
		gap: 0.5rem;
		padding: 0.6rem 0.9rem;
		/* HARUS di atas .menu-backdrop (z-index 20): backdrop-filter membuat
		   stacking context sendiri di level 0, jadi popover di dalamnya
		   (model/title, z-index 50) ter-render DI BAWAH backdrop dan tidak
		   bisa diklik — klik malah menutup menu. 25 = di atas backdrop 20,
		   di bawah sidebar 35 dan backdrop drawer mobile 30. */
		position: relative;
		z-index: 25;
		/* Kaca: bar atas mengambang di atas konten. */
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border-bottom: 1px solid var(--glass-border);
	}
	.title-wrap,
	.model-wrap {
		position: relative;
	}
	.title-btn,
	.model-btn {
		display: flex;
		align-items: center;
		gap: 0.3rem;
		padding: 0.4rem 0.6rem;
		border-radius: 10px;
		font-weight: 600;
		font-size: 0.95rem;
		color: var(--text);
		max-width: 55vw;
	}
	.title-btn:hover,
	.model-btn:hover {
		background: var(--sidebar-hover);
	}
	.title-btn svg,
	.model-btn svg {
		width: 1rem;
		height: 1rem;
		color: var(--muted);
		flex-shrink: 0;
	}
	.title-text {
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.model-btn {
		color: var(--muted);
		font-weight: 500;
	}
	.model-item {
		justify-content: space-between;
	}
	.model-item:disabled {
		opacity: 0.6;
		cursor: default;
	}
	.top-right {
		margin-left: auto;
		display: flex;
		gap: 0.5rem;
		align-items: center;
	}

	/* ---------- Messages ---------- */
	.messages {
		flex: 1;
		overflow-y: auto;
		display: flex;
		flex-direction: column;
	}
	.center-col {
		margin: auto;
	}
	.msg-col {
		width: 100%;
		max-width: 768px;
		margin: 0 auto;
		padding: 1rem 1rem 2rem;
		display: flex;
		flex-direction: column;
		gap: 1.5rem;
	}
	.msg {
		display: flex;
		flex-direction: column;
	}
	.msg.user {
		align-items: flex-end;
	}
	.msg.user .msg-content {
		background: var(--bubble-user);
		border-radius: 24px;
		padding: 0.65rem 1rem;
		max-width: 70%;
		white-space: pre-wrap;
		word-break: break-word;
	}

	/* ---------- Lampiran: chip pratinjau + galeri bubble + lightbox ---------- */
	.pending-chips {
		display: flex;
		flex-wrap: wrap;
		gap: 0.5rem;
		margin-bottom: 0.5rem;
	}
	.chip {
		/* Kaca: chip mengambang di atas composer. */
		position: relative;
		display: flex;
		align-items: center;
		gap: 0.5rem;
		max-width: 100%;
		padding: 0.4rem 1.6rem 0.4rem 0.4rem;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border: 1px solid var(--glass-border);
		border-radius: 12px;
		overflow: hidden;
	}
	.chip-error {
		border-color: var(--danger);
	}
	.chip-thumb {
		width: 40px;
		height: 40px;
		object-fit: cover;
		border-radius: 8px;
		flex-shrink: 0;
		background: var(--bg-2);
	}
	.chip-file-icon {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 40px;
		height: 40px;
		border-radius: 8px;
		background: var(--bg-2);
		color: var(--muted);
		flex-shrink: 0;
	}
	.chip-file-icon svg {
		width: 1.2rem;
		height: 1.2rem;
	}
	.chip-meta {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.chip-name {
		font-size: 0.85rem;
		font-weight: 600;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		max-width: 180px;
	}
	.chip-size {
		font-size: 0.75rem;
		color: var(--muted);
	}
	.chip-progress {
		position: absolute;
		left: 0;
		bottom: 0;
		height: 3px;
		background: var(--link);
		transition: width 0.2s ease;
	}
	.chip-remove {
		position: absolute;
		top: 0.1rem;
		right: 0.3rem;
		border: none;
		background: none;
		color: var(--muted);
		font-size: 1.1rem;
		line-height: 1;
		cursor: pointer;
		padding: 0.1rem 0.2rem;
	}
	.chip-remove:hover {
		color: var(--text);
	}
	.att-gallery {
		display: flex;
		flex-direction: column;
		gap: 0.5rem;
		max-width: 70%;
		align-items: flex-end;
	}
	.att-img-btn {
		padding: 0;
		border: none;
		background: none;
		cursor: zoom-in;
		max-width: 100%;
	}
	.att-img {
		display: block;
		max-width: 320px;
		max-height: 320px;
		width: 100%;
		border-radius: 16px;
		object-fit: cover;
	}
	.att-video {
		display: block;
		max-width: 320px;
		width: 100%;
		border-radius: 16px;
		background: #000;
	}
	.att-file {
		display: flex;
		align-items: center;
		gap: 0.6rem;
		padding: 0.6rem 0.8rem;
		border-radius: 16px;
		background: var(--bubble-user);
		color: var(--text);
		text-decoration: none;
		max-width: 320px;
	}
	.att-file:hover {
		filter: brightness(0.97);
	}
	.att-file-icon {
		display: flex;
		flex-shrink: 0;
		color: var(--muted);
	}
	.att-file-icon svg {
		width: 1.4rem;
		height: 1.4rem;
	}
	.att-file-meta {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.att-file-name {
		font-size: 0.88rem;
		font-weight: 600;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.att-file-size {
		font-size: 0.75rem;
		color: var(--muted);
	}
	.lightbox {
		position: fixed;
		inset: 0;
		z-index: 100;
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		gap: 0.75rem;
		padding: 1rem;
		background: rgba(0, 0, 0, 0.85);
		cursor: zoom-out;
	}
	.lightbox img {
		max-width: 100%;
		max-height: 85dvh;
		border-radius: 12px;
		object-fit: contain;
	}
	.lightbox-caption {
		color: #fff;
		font-size: 0.85rem;
		word-break: break-all;
	}
	.lightbox-close {
		position: absolute;
		top: 0.75rem;
		right: 1rem;
		border: none;
		background: none;
		color: #fff;
		font-size: 2rem;
		line-height: 1;
		cursor: pointer;
	}
	.msg.assistant .msg-content {
		white-space: normal;
		word-break: break-word;
	}
	.msg-actions {
		display: flex;
		flex-wrap: wrap;
		gap: 0.15rem;
		margin-top: 0.4rem;
	}
	.action-btn {
		display: inline-flex;
		align-items: center;
		gap: 0.3rem;
		padding: 0.35rem 0.5rem;
		border-radius: 8px;
		color: var(--muted);
		font-size: 0.82rem;
	}
	.action-btn:hover {
		background: var(--sidebar-hover);
		color: var(--text);
	}
	.action-btn.active {
		color: var(--link);
	}
	.action-btn svg {
		width: 1rem;
		height: 1rem;
	}

	/* ---------- Indikator mengetik (3 titik memantul + teks shimmer) ---------- */
	.typing-indicator {
		display: flex;
		align-items: center;
		gap: 0.6rem;
		padding: 0.25rem 0;
	}
	/* Indikator progres generate media (v1): baris yang sama dengan
	   typing-indicator + bilah progres tipis di bawah teks. */
	.media-progress {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 0.6rem;
		padding: 0.25rem 0;
	}
	.media-progress-bar {
		flex-basis: 100%;
		max-width: 220px;
		height: 4px;
		border-radius: 999px;
		background: var(--border);
		overflow: hidden;
	}
	.media-progress-bar > span {
		display: block;
		height: 100%;
		border-radius: 999px;
		background: var(--accent);
		transition: width 0.4s ease;
	}
	.typing-dots {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		height: 1rem;
	}
	.typing-dots span {
		width: 7px;
		height: 7px;
		border-radius: 999px;
		background: var(--muted);
		animation: typing-bounce 1.2s ease-in-out infinite;
	}
	.typing-dots span:nth-child(2) {
		animation-delay: 0.15s;
	}
	.typing-dots span:nth-child(3) {
		animation-delay: 0.3s;
	}
	@keyframes typing-bounce {
		0%,
		60%,
		100% {
			transform: translateY(0);
			opacity: 0.45;
		}
		30% {
			transform: translateY(-5px);
			opacity: 1;
		}
	}
	.typing-text {
		font-size: 0.85rem;
		color: var(--muted);
		/* Shimmer halus: gradasi abu-abu bergerak di atas teks. */
		background: linear-gradient(
			90deg,
			var(--muted) 0%,
			var(--muted) 40%,
			var(--text) 50%,
			var(--muted) 60%,
			var(--muted) 100%
		);
		background-size: 200% 100%;
		-webkit-background-clip: text;
		background-clip: text;
		color: transparent;
		animation: typing-shimmer 2.4s linear infinite;
	}
	@keyframes typing-shimmer {
		0% {
			background-position: 100% 0;
		}
		100% {
			background-position: -100% 0;
		}
	}
	/* Hormati prefers-reduced-motion: indikator statis, tanpa animasi. */
	@media (prefers-reduced-motion: reduce) {
		.typing-dots span,
		.typing-text {
			animation: none;
		}
		.typing-dots span {
			opacity: 0.7;
		}
		.typing-text {
			background: none;
			color: var(--muted);
		}
	}

	/* ---------- Empty state ---------- */
	.empty {
		margin: auto;
		width: 100%;
		max-width: 768px;
		padding: 1rem;
		display: flex;
		flex-direction: column;
		gap: 1rem;
	}
	.empty h1 {
		font-size: 1.75rem;
		font-weight: 500;
		text-align: center;
		margin: 0;
		line-height: 1.3;
	}
	.suggestions {
		position: relative;
		display: flex;
		flex-wrap: wrap;
		gap: 0.5rem;
		justify-content: center;
	}
	.sugg-pill {
		display: inline-flex;
		align-items: center;
		border: 1px solid var(--glass-border);
		border-radius: 999px;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		overflow: hidden;
		box-shadow: var(--glass-shadow);
	}
	.sugg-pill:hover {
		background: var(--sidebar-hover);
	}
	.sugg-text {
		padding: 0.5rem 0.25rem 0.5rem 0.9rem;
		font-size: 0.9rem;
		text-align: left;
	}
	.sugg-x {
		padding: 0.5rem 0.6rem 0.5rem 0.25rem;
		color: var(--muted);
		font-size: 1.05rem;
		line-height: 1;
	}
	.sugg-x:hover {
		color: var(--text);
	}
	.sugg-more {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 2.1rem;
		height: 2.1rem;
		border: 1px solid var(--glass-border);
		border-radius: 999px;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		color: var(--muted);
	}
	.sugg-more:hover {
		background: var(--sidebar-hover);
		color: var(--text);
	}
	.sugg-more svg {
		width: 1.05rem;
		height: 1.05rem;
	}
	.caps-card {
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border: 1px solid var(--glass-border);
		border-radius: 14px;
		padding: 1rem 1.1rem;
		text-align: left;
		box-shadow: var(--glass-shadow);
	}
	.caps-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		margin-bottom: 0.5rem;
	}
	.caps-card ul {
		margin: 0;
		padding-left: 1.2rem;
		color: var(--muted);
	}
	.caps-card li {
		margin: 0.35rem 0;
	}
	.caps-card li strong {
		color: var(--text);
	}

	/* ---------- Composer ---------- */
	.composer-zone {
		width: 100%;
		max-width: 768px;
		margin: 0 auto;
		padding: 0 1rem 0.75rem;
	}
	.messages .composer-zone {
		padding: 0 1rem;
	}
	.composer {
		position: relative;
		/* HARUS di atas .menu-backdrop (z-index 20): backdrop-filter membuat
		   stacking context sendiri di level 0, jadi popover attach di
		   dalamnya (Foto/Video/File, z-index 50) ter-render DI BAWAH
		   backdrop dan tidak bisa diklik. 25 = di atas backdrop 20, di
		   bawah sidebar 35 dan backdrop drawer mobile 30. */
		z-index: 25;
		display: flex;
		align-items: flex-end;
		gap: 0.4rem;
		/* Kaca: composer mengambang di atas daftar pesan. */
		background: var(--glass-composer);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border: 1px solid var(--glass-border);
		border-radius: 28px;
		box-shadow: var(--glass-shadow);
		padding: 0.5rem 0.6rem;
	}
	.attach-wrap {
		position: relative;
		display: flex;
	}
	.composer textarea {
		flex: 1;
		border: none;
		background: transparent;
		padding: 0.45rem 0.25rem;
		resize: none;
		min-height: 28px;
		max-height: 200px;
		font-size: 1rem;
		line-height: 1.5;
		overflow-y: auto;
	}
	.composer textarea:focus {
		outline: none;
	}
	.send-btn {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 2.1rem;
		height: 2.1rem;
		border-radius: 999px;
		background: var(--accent);
		color: var(--on-accent);
		flex-shrink: 0;
		margin-bottom: 0.1rem;
	}
	.send-btn.idle {
		background: var(--sidebar-hover);
		color: var(--muted);
		opacity: 1;
	}
	.send-btn svg {
		width: 1.15rem;
		height: 1.15rem;
	}
	.footer {
		text-align: center;
		font-size: 0.75rem;
		color: var(--muted);
		margin: 0.55rem 0 0;
		line-height: 1.5;
	}
	.msg-error {
		width: 100%;
		max-width: 768px;
		margin: 0 auto 0.5rem;
	}

	/* ---------- Rail (desktop, sidebar di-collapse) ---------- */
	@media (min-width: 768px) {
		.sidebar.rail {
			width: 48px;
			padding: 0.75rem 0.4rem;
			align-items: center;
		}
		.sidebar.rail .side-top,
		.sidebar.rail .search-box,
		.sidebar.rail .conv-list,
		.sidebar.rail .promo-card,
		.sidebar.rail .guest-links,
		.sidebar.rail .side-label,
		.sidebar.rail .profile-meta {
			display: none;
		}
		.sidebar.rail .rail-expand {
			display: inline-flex;
		}
		.sidebar.rail .side-item {
			justify-content: center;
			padding: 0.55rem 0;
		}
		.sidebar.rail .side-bottom {
			border-top: none;
			padding-top: 0;
			margin-top: auto;
			align-items: center;
		}
		.sidebar.rail .upgrade-pill {
			padding: 0.55rem 0;
		}
		.sidebar.rail .profile-btn {
			padding: 0.45rem 0;
			justify-content: center;
		}
		.sidebar.rail .profile-pop {
			left: 52px;
			right: auto;
			bottom: 12px;
			width: 240px;
		}
		.backdrop {
			display: none;
		}
	}

	/* ---------- Mobile: drawer ---------- */
	@media (max-width: 767px) {
		.sidebar {
			position: fixed;
			top: 0;
			bottom: 0;
			left: 0;
			width: 280px;
			max-width: 85vw;
			transform: translateX(-105%);
			transition: transform 0.2s ease;
			box-shadow: var(--shadow-lg);
		}
		.sidebar.open {
			transform: translateX(0);
		}
		.sidebar.rail {
			/* di mobile rail tidak dipakai — drawer penuh saat terbuka */
			width: 280px;
		}
		.msg.user .msg-content {
			max-width: 85%;
		}
		.empty h1 {
			font-size: 1.5rem;
		}
		.topbar {
			padding: 0.5rem 0.6rem;
		}
		.top-right .btn {
			padding: 0.4rem 0.8rem;
			font-size: 0.85rem;
		}
		.action-btn span {
			display: none;
		}
		.action-btn {
			padding: 0.4rem;
		}
	}

	/* Lebar tersempit (Fold cover 344px): top bar tidak boleh membungkus. */
	@media (max-width: 400px) {
		.top-right .btn-ghost {
			display: none;
		}
		.top-right .btn {
			white-space: nowrap;
		}
		.model-btn span {
			white-space: nowrap;
		}
		.title-btn,
		.model-btn {
			max-width: 42vw;
		}
	}
</style>
