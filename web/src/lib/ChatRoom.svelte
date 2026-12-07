<script lang="ts">
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import {
		ApiError,
		deleteConversation,
		getConversation,
		getUsage,
		isLoggedIn,
		listConversations,
		streamChat,
		type ChatMessage,
		type Conversation,
		type Usage
	} from '$lib/api';

	interface Props {
		id?: string | null;
	}
	let { id = null }: Props = $props();

	const MODEL = 'muse-spark';

	let conversations = $state<Conversation[]>([]);
	let messages = $state<ChatMessage[]>([]);
	let conversationId = $state<string | null>(null);
	let input = $state('');
	let streaming = $state(false);
	let loading = $state(false);
	let error = $state('');
	let usage = $state<Usage | null>(null);
	let sidebarOpen = $state(false);
	let scrollBox: HTMLDivElement | undefined = $state();
	let textarea: HTMLTextAreaElement | undefined = $state();

	// Tamu boleh chat tanpa login (limit server: 5 conversation baru / 30 mnt).
	$effect(() => {
		if (scrollBox) {
			scrollBox.scrollTop = scrollBox.scrollHeight;
		}
	});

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
			error = e instanceof ApiError ? e.message : 'Gagal memuat conversation.';
			messages = [];
		} finally {
			loading = false;
		}
	}

	onMount(async () => {
		conversationId = id;
		await Promise.all([refreshList(), refreshUsage()]);
		if (id) await loadConversation(id);
	});

	function newChat() {
		conversationId = null;
		messages = [];
		error = '';
		input = '';
		sidebarOpen = false;
		goto('/chat', { replaceState: true });
		textarea?.focus();
	}

	async function openConversation(c: Conversation) {
		sidebarOpen = false;
		goto(`/chat/${c.id}`);
		await loadConversation(c.id);
	}

	async function handleDelete(e: MouseEvent, c: Conversation) {
		e.stopPropagation();
		if (!confirm(`Hapus chat "${c.title ?? 'tanpa judul'}"?`)) return;
		try {
			await deleteConversation(c.id);
			conversations = conversations.filter((x) => x.id !== c.id);
			if (conversationId === c.id) newChat();
		} catch (err) {
			error = err instanceof ApiError ? err.message : 'Gagal menghapus chat.';
		}
	}

	async function send() {
		const text = input.trim();
		if (!text || streaming) return;
		if (text.length > 4000 && (!usage || usage.role === 'free')) {
			error = 'Pesan free max 4.000 karakter. Upgrade VIP untuk pesan lebih panjang.';
			return;
		}
		error = '';
		input = '';
		messages = [...messages, { role: 'user', content: text }];
		const assistantIndex = messages.length;
		messages = [...messages, { role: 'assistant', content: '' }];
		streaming = true;
		await streamChat(
			{ conversation_id: conversationId, model: MODEL, messages: [{ role: 'user', content: text }] },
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
				onDone: () => {
					streaming = false;
					refreshList();
					refreshUsage();
				},
				onError: (err) => {
					streaming = false;
					const msg = err instanceof ApiError ? err.message : err.message;
					// Bila jawaban sudah mengalir sebagian, biarkan; kalau belum ada, hapus balon kosong.
					if (!messages[assistantIndex]?.content) {
						messages = messages.filter((_, i) => i !== assistantIndex);
					}
					error =
						err instanceof ApiError && err.status === 429
							? `${msg} — login untuk limit mingguan 50 jt token, atau upgrade VIP.`
							: msg;
					refreshUsage();
				}
			}
		);
	}

	function usagePercent(): number {
		if (!usage || usage.limit === null) return 0;
		return Math.min(100, Math.round((usage.total_tokens_estimated / usage.limit) * 100));
	}
</script>

<svelte:head>
	<title>{conversationId ? 'Chat' : 'Chat Baru'} — AiSenpai</title>
</svelte:head>

<div class="chat-shell">
	<button class="sidebar-toggle" onclick={() => (sidebarOpen = !sidebarOpen)} aria-label="Daftar chat">
		☰
	</button>

	<aside class="sidebar" class:open={sidebarOpen}>
		<button class="btn new-chat" onclick={newChat}>+ Chat baru</button>
		{#if !isLoggedIn()}
			<p class="small muted guest-note">
				Kamu masuk sebagai <b>tamu</b> — max 5 chat baru per 30 menit. History tamu bisa dipindah
				setelah login.
			</p>
			<a class="btn btn-ghost btn-sm" href="/masuk">Masuk / Daftar</a>
		{:else if usage}
			<div class="usage-mini">
				<div class="small">
					Kuota minggu ini: <b>{usage.total_tokens_estimated.toLocaleString('id-ID')}</b>
					{#if usage.limit !== null}
						/ {usage.limit.toLocaleString('id-ID')}
					{:else}
						(tanpa batas)
					{/if}
				</div>
				{#if usage.limit !== null}
					<div class="progress"><div style="width: {usagePercent()}%"></div></div>
				{/if}
			</div>
		{/if}
		<nav class="conv-list">
			{#each conversations as c (c.id)}
				<div
					class="conv-item"
					class:active={c.id === conversationId}
					onclick={() => openConversation(c)}
					onkeydown={(e) => e.key === 'Enter' && openConversation(c)}
					role="button"
					tabindex="0"
				>
					<span class="conv-title">{c.title ?? 'Chat baru'}</span>
					<button
						class="conv-del"
						aria-label="Hapus chat"
						onclick={(e) => handleDelete(e, c)}>×</button
					>
				</div>
			{:else}
				<p class="small muted">Belum ada chat. Mulai dari bawah.</p>
			{/each}
		</nav>
	</aside>

	<section class="main">
		<div class="messages" bind:this={scrollBox}>
			{#if loading}
				<p class="muted">Memuat chat…</p>
			{:else if messages.length === 0}
				<div class="empty">
					<h2>Halo! Ada yang bisa dibantu?</h2>
					<p class="muted">Tanya apa saja ke Muse Spark. Contoh:</p>
					<div class="suggestions">
						<button
							onclick={() => {
								input = 'Jelaskan fotosintesis dengan bahasa sederhana.';
								textarea?.focus();
							}}>Jelaskan fotosintesis dengan bahasa sederhana</button
						>
						<button
							onclick={() => {
								input = 'Buatkan ide nama kafe kopi yang unik.';
								textarea?.focus();
							}}>Buatkan ide nama kafe kopi yang unik</button
						>
						<button
							onclick={() => {
								input = 'Tuliskan pantun tentang hujan.';
								textarea?.focus();
							}}>Tuliskan pantun tentang hujan</button
						>
					</div>
				</div>
			{:else}
				{#each messages as m, i (i)}
					<div class="msg {m.role}">
						<div class="msg-role">{m.role === 'user' ? 'Kamu' : 'AiSenpai'}</div>
						<div class="msg-content">{m.content}</div>
					</div>
				{/each}
				{#if streaming}
					<p class="small muted">AiSenpai sedang mengetik…</p>
				{/if}
			{/if}
		</div>

		{#if error}
			<p class="error">{error}</p>
		{/if}

		<form
			class="composer"
			onsubmit={(e) => {
				e.preventDefault();
				send();
			}}
		>
			<textarea
				bind:this={textarea}
				bind:value={input}
				rows="2"
				placeholder="Tulis pesan… (Enter untuk kirim, Shift+Enter baris baru)"
				onkeydown={(e) => {
					if (e.key === 'Enter' && !e.shiftKey) {
						e.preventDefault();
						send();
					}
				}}
			></textarea>
			<button class="btn" type="submit" disabled={streaming || !input.trim()}>Kirim</button>
		</form>
		<p class="small muted model-note">
			Model: <code>muse-spark</code> · Token adalah estimasi, bukan hitungan resmi upstream.
		</p>
	</section>
</div>

<style>
	.chat-shell {
		display: flex;
		height: calc(100vh - 57px);
		position: relative;
	}
	.sidebar-toggle {
		display: none;
		position: absolute;
		top: 0.5rem;
		left: 0.5rem;
		z-index: 20;
		background: var(--bg-3);
		border: 1px solid var(--border);
		border-radius: 8px;
		padding: 0.4rem 0.7rem;
		font-size: 1.1rem;
	}
	.sidebar {
		width: 280px;
		flex-shrink: 0;
		border-right: 1px solid var(--border);
		background: var(--bg-2);
		padding: 1rem;
		overflow-y: auto;
		display: flex;
		flex-direction: column;
		gap: 0.75rem;
	}
	.new-chat {
		width: 100%;
	}
	.guest-note {
		margin: 0;
	}
	.usage-mini {
		font-size: 0.85rem;
	}
	.usage-mini .progress {
		margin-top: 0.4rem;
	}
	.conv-list {
		display: flex;
		flex-direction: column;
		gap: 0.25rem;
		overflow-y: auto;
	}
	.conv-item {
		display: flex;
		align-items: center;
		gap: 0.5rem;
		padding: 0.55rem 0.6rem;
		border-radius: 8px;
		cursor: pointer;
	}
	.conv-item:hover {
		background: var(--bg-3);
	}
	.conv-item.active {
		background: var(--bg-3);
		border: 1px solid var(--border);
	}
	.conv-title {
		flex: 1;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		font-size: 0.92rem;
	}
	.conv-del {
		color: var(--muted);
		font-size: 1.1rem;
		line-height: 1;
		padding: 0 0.25rem;
		border-radius: 6px;
	}
	.conv-del:hover {
		color: #ff6b6b;
		background: var(--bg);
	}
	.main {
		flex: 1;
		display: flex;
		flex-direction: column;
		min-width: 0;
		padding: 1rem;
		gap: 0.75rem;
	}
	.messages {
		flex: 1;
		overflow-y: auto;
		display: flex;
		flex-direction: column;
		gap: 1rem;
		padding: 0.5rem 0.25rem;
	}
	.empty {
		margin: auto;
		text-align: center;
		max-width: 520px;
	}
	.suggestions {
		display: flex;
		flex-direction: column;
		gap: 0.5rem;
		margin-top: 1rem;
	}
	.suggestions button {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 0.6rem 1rem;
		text-align: left;
	}
	.suggestions button:hover {
		background: var(--bg-3);
	}
	.msg {
		max-width: 820px;
	}
	.msg.user {
		align-self: flex-end;
		background: var(--bg-3);
		border: 1px solid var(--border);
		border-radius: 12px 12px 4px 12px;
		padding: 0.75rem 1rem;
	}
	.msg.assistant {
		align-self: flex-start;
		width: 100%;
	}
	.msg-role {
		font-size: 0.8rem;
		font-weight: 700;
		color: var(--muted);
		margin-bottom: 0.25rem;
	}
	.msg-content {
		white-space: pre-wrap;
		word-break: break-word;
	}
	.composer {
		display: flex;
		gap: 0.5rem;
		align-items: flex-end;
	}
	.composer textarea {
		resize: vertical;
		min-height: 44px;
		max-height: 160px;
	}
	.model-note {
		text-align: center;
		margin: 0;
	}
	@media (max-width: 768px) {
		.sidebar-toggle {
			display: block;
		}
		.sidebar {
			position: absolute;
			top: 0;
			bottom: 0;
			left: 0;
			z-index: 15;
			transform: translateX(-100%);
			transition: transform 0.2s;
			box-shadow: 0 0 24px rgba(0, 0, 0, 0.5);
		}
		.sidebar.open {
			transform: translateX(0);
		}
		.main {
			padding-top: 3rem;
		}
	}
</style>
