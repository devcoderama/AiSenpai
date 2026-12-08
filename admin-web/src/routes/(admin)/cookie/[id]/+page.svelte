<script lang="ts">
	import Icon from '$lib/Icon.svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/stores';
	import {
		deleteCookie,
		fetchCookie,
		fetchCookieGuestUsers,
		formatDate,
		getCookieUsage,
		HttpError,
		patchCookie,
		refreshCookie,
		replaceCookieHeader,
		testChatCookie,
		testCookie,
		type AffectedUser,
		type CookieGuestSeen,
		type CookiePinnedUser,
		type CookieUsage,
		type UpstreamCookie
	} from '$lib/api';
	import { dict, fmtNum, t } from '$lib/i18n';
	import ConfirmBar from '$lib/ConfirmBar.svelte';
	import Skeleton from '$lib/Skeleton.svelte';
	import Toggle from '$lib/Toggle.svelte';
	import { onMount } from 'svelte';

	let cookie = $state<UpstreamCookie | null>(null);
	let affected = $state<AffectedUser[]>([]);
	// Pengguna yang pernah terhubung (migrasi 0006) — dipisah dari
	// "User yang terdampak" (assignment VIP/free aktif).
	let pinnedUsers = $state<CookiePinnedUser[]>([]);
	let guestSeen = $state<CookieGuestSeen[]>([]);
	let guestUsersLoading = $state(false);
	let loading = $state(true);
	let error = $state('');
	let notice = $state('');
	let busy = $state('');

	// Edit label / flag tamu.
	let editLabel = $state('');
	let editGuest = $state(false);

	// Ganti header.
	let showReplace = $state(false);
	let newHeader = $state('');

	// Konfirmasi hapus.
	let confirmDelete = $state(false);

	// Sisa token upstream (probe RSC, Fase 2) + uji chat penuh (browser).
	let usage = $state<CookieUsage | null>(null);
	let usageChecked = $state(false);
	let testChatSnippet = $state('');

	const id = $derived($page.params.id ?? '');

	onMount(() => muat());

	async function muat() {
		loading = true;
		error = '';
		try {
			const res = await fetchCookie(id);
			cookie = res.cookie;
			affected = res.affected_users;
			editLabel = res.cookie.label;
			editGuest = res.cookie.is_guest;
			// "Pernah terhubung" dimuat terpisah — gagal tidak boleh
			// merusak halaman detail.
			guestUsersLoading = true;
			try {
				const gu = await fetchCookieGuestUsers(id);
				pinnedUsers = gu.login_users;
				guestSeen = gu.guest_seen;
			} catch {
				pinnedUsers = [];
				guestSeen = [];
			} finally {
				guestUsersLoading = false;
			}
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().cookies.loadDetailError;
		} finally {
			loading = false;
		}
	}

	function statusLabel(s: string): string {
		const d = t().cookies;
		switch (s) {
			case 'active':
				return d.statusActive;
			case 'dead':
				return d.statusDead;
			case 'rate_limited':
				return d.statusRateLimited;
			case 'blocked':
				return d.statusBlocked;
			case 'disabled':
				return d.statusDisabled;
			default:
				return s;
		}
	}

	async function uji() {
		busy = 'test';
		error = '';
		notice = '';
		try {
			const res = await testCookie(id);
			const d = t().cookies;
			notice = res.ok
				? d.testOkDetail(res.vm_state ?? d.unknownVm, statusLabel(res.status_baru))
				: d.testFailDetail(res.detail, statusLabel(res.status_baru));
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().cookies.testError;
		} finally {
			busy = '';
		}
	}

	async function cekUsage() {
		busy = 'usage';
		error = '';
		notice = '';
		try {
			const res = await getCookieUsage(id);
			usage = res.usage;
			usageChecked = true;
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().cookies.usageError;
		} finally {
			busy = '';
		}
	}

	function usageStatusLabel(s: string): string {
		const d = t().cookies;
		switch (s) {
			case 'sufficient':
				return d.usageSufficient;
			case 'exhausted':
				return d.usageExhausted;
			default:
				return d.usageUnknown;
		}
	}

	/** Warna badge sisa token tersimpan: <80% hijau, >=80% kuning, habis merah. */
	function tokenBadgeClass(c: UpstreamCookie): string {
		if (c.token_status === 'exhausted') return 'dead';
		if (c.token_percent_used === null || c.token_percent_used === undefined)
			return 'disabled';
		if (c.token_percent_used >= 100) return 'dead';
		if (c.token_percent_used >= 80) return 'rate_limited';
		return 'active';
	}

	async function ujiChat() {
		busy = 'testchat';
		error = '';
		notice = '';
		testChatSnippet = '';
		try {
			const res = await testChatCookie(id, 'ping');
			const d = t().cookies;
			notice = res.ok
				? d.testChatOk(res.first_token_ms ?? 0)
				: d.testChatFail(res.detail ?? d.unknownError);
			testChatSnippet = res.snippet;
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().cookies.testChatError;
		} finally {
			busy = '';
		}
	}

	async function refresh() {
		busy = 'refresh';
		error = '';
		notice = '';
		try {
			const res = await refreshCookie(id);
			const d = t().cookies;
			notice = res.ok
				? d.refreshOkDetail(res.vm_state ?? d.unknownVm, statusLabel(res.status_baru))
				: d.refreshFailDetail(res.detail, statusLabel(res.status_baru));
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().cookies.refreshError;
		} finally {
			busy = '';
		}
	}

	async function simpanMeta() {
		if (!cookie) return;
		busy = 'meta';
		error = '';
		notice = '';
		try {
			const res = await patchCookie(id, {
				label: editLabel.trim() || cookie.label,
				is_guest: editGuest
			});
			cookie = res.cookie;
			notice = t().cookies.metaSaved;
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().cookies.saveError;
		} finally {
			busy = '';
		}
	}

	async function gantiHeader() {
		if (!newHeader.trim()) {
			error = t().cookies.pasteFirst;
			return;
		}
		busy = 'header';
		error = '';
		notice = '';
		try {
			const res = await replaceCookieHeader(id, { cookie_header: newHeader.trim() });
			const d = t().cookies;
			notice = res.test.ok
				? d.replaceOk(res.test.vm_state ?? d.unknownVm)
				: d.replaceFail(res.test.error ?? d.unknownError);
			newHeader = '';
			showReplace = false;
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().cookies.replaceError;
		} finally {
			busy = '';
		}
	}

	async function hapus() {
		busy = 'delete';
		error = '';
		try {
			await deleteCookie(id);
			goto('/cookie');
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().cookies.deleteError;
			confirmDelete = false;
		} finally {
			busy = '';
		}
	}
</script>

{#if loading}
	<p class="muted">{$dict.common.loading}</p>
{:else if error && !cookie}
	<div class="error">{error}</div>
	<div class="actions"><button onclick={muat}>{$dict.common.retry}</button></div>
{:else if cookie}
	<div class="actions" style="justify-content: flex-start;">
		<a class="btn btn-ghost" href="/cookie"><Icon name="arrow-left" /> {$dict.cookies.title}</a>
	</div>
	<h1>{cookie.label}</h1>
	<p class="muted">
		<span class="badge badge-{cookie.status}">{statusLabel(cookie.status)}</span>
		{#if cookie.expires_soon}
			<span class="badge badge-rate_limited" title={$dict.cookies.expirySoonHint}
				>{$dict.cookies.expirySoon}</span
			>
		{/if}
		{#if cookie.is_guest}
			<span class="badge badge-free">{$dict.cookies.guestBadge}</span>
		{/if}
	</p>
	<details class="muted">
		<summary>{$dict.common.moreDetails}</summary>
		<ul>
			<li>{$dict.cookies.allocAdmin}</li>
			<li>{$dict.cookies.allocVip}</li>
			<li>{$dict.cookies.allocFree}</li>
			<li>{$dict.cookies.allocGuest}</li>
			<li>{$dict.cookies.modeNote}</li>
		</ul>
	</details>

	{#if error}
		<div class="error">{error}</div>
	{/if}
	{#if notice}
		<div class="card">{notice}</div>
	{/if}

	<div class="card">
		<div class="table-wrap">
			<table>
				<tbody>
					<tr><th>{$dict.cookies.colNames}</th><td>{cookie.cookie_names.join(', ') || '—'}</td></tr>
					<tr>
						<th>{$dict.cookies.colToken}</th>
						<td>
							{#if cookie.token_status === 'exhausted'}
								<span class="badge badge-dead">{$dict.cookies.tokenExhausted}</span>
							{:else if cookie.token_percent_used !== null && cookie.token_percent_used !== undefined}
								<span class="badge badge-{tokenBadgeClass(cookie)}"
									>{$dict.cookies.tokenUsed(cookie.token_percent_used)}</span
								>
							{:else}
								—
							{/if}
							{#if cookie.token_label}
								<br /><span class="muted" style="font-size: 0.85rem;">{cookie.token_label}</span>
							{/if}
						</td>
					</tr>
					<tr>
						<th>{$dict.cookies.colTokenStatus}</th>
						<td>{cookie.token_status ? usageStatusLabel(cookie.token_status) : '—'}</td>
					</tr>
					<tr>
						<th>{$dict.cookies.colTokenChecked}</th>
						<td>{formatDate(cookie.token_checked_at)}</td>
					</tr>
					<tr>
						<th>{$dict.cookies.colUseCount}</th>
						<td>{fmtNum(cookie.use_count)} {$dict.cookies.requestsSuffix}</td>
					</tr>
					<tr><th>{$dict.cookies.colExpiry2}</th><td>{formatDate(cookie.expires_at)}</td></tr>
					<tr><th>{$dict.cookies.colLastCheck2}</th><td>{formatDate(cookie.last_checked_at)}</td></tr>
					<tr><th>{$dict.cookies.colLastUsed}</th><td>{formatDate(cookie.last_used_at)}</td></tr>
					<tr>
						<th>{$dict.cookies.colRotation}</th>
						<td>
							{formatDate(cookie.rotation_noted_at)}
							{#if cookie.last_rotation_names?.length}
								<span class="muted">({cookie.last_rotation_names.join(', ')})</span>
							{/if}
							{#if cookie.rotation_noted_at}
								<span class="muted">{$dict.cookies.rotationNote}</span>
							{/if}
						</td>
					</tr>
					<tr><th>{$dict.cookies.colLastError}</th><td>{cookie.last_error ?? '—'}</td></tr>
					<tr><th>{$dict.cookies.colCreated}</th><td>{formatDate(cookie.created_at)}</td></tr>
				</tbody>
			</table>
		</div>
		<div class="actions">
			<button class="btn" disabled={busy !== ''} onclick={uji}>
				{busy === 'test' ? $dict.cookies.testing : $dict.cookies.testBtn}
			</button>
			<button disabled={busy !== ''} onclick={refresh}>
				{busy === 'refresh' ? $dict.cookies.refreshing : $dict.cookies.refreshBtn}
			</button>
			<button disabled={busy !== ''} onclick={cekUsage}>
				{busy === 'usage' ? $dict.cookies.usageChecking : $dict.cookies.usageBtn}
			</button>
			<button disabled={busy !== ''} onclick={ujiChat}>
				{busy === 'testchat' ? $dict.cookies.testChatting : $dict.cookies.testChatBtn}
			</button>
			<button
				disabled={busy !== ''}
				onclick={() => {
					showReplace = !showReplace;
					confirmDelete = false;
				}}
			>
				{$dict.cookies.replaceBtn}
			</button>
			<button
				class="btn-danger"
				disabled={busy !== ''}
				onclick={() => {
					confirmDelete = true;
					showReplace = false;
				}}
			>
				{$dict.cookies.deleteBtn}
			</button>
		</div>
	</div>

	<div class="card">
		<h2 style="margin-top: 0;">{$dict.cookies.usageTitle}</h2>
		<p class="muted">{$dict.cookies.usageHint}</p>
		<details class="muted">
			<summary>{$dict.common.moreDetails}</summary>
			<p class="muted">{$dict.cookies.usageMore}</p>
		</details>
		{#if usage}
			<div class="table-wrap">
				<table>
					<tbody>
						<tr>
							<th>{$dict.cookies.usageColStatus}</th>
							<td><span class="badge badge-{usage.status === 'sufficient' ? 'active' : usage.status === 'exhausted' ? 'rate_limited' : 'blocked'}">{usageStatusLabel(usage.status)}</span></td>
						</tr>
						<tr><th>{$dict.cookies.usageColSubscription}</th><td>{usage.subscription_type ?? '—'} — {usage.tier_name ?? '—'} ({usage.tier_code ?? '—'})</td></tr>
						<tr><th>{$dict.cookies.usageColPercent}</th><td>{usage.percent_used !== null ? `${usage.percent_used}%` : '—'}</td></tr>
						<tr><th>{$dict.cookies.usageColQuota}</th><td>{usage.quota_status ?? '—'}</td></tr>
						<tr>
							<th>{$dict.cookies.usageColReset}</th>
							<td>{usage.resets_at ? formatDate(new Date(usage.resets_at * 1000).toISOString()) : '—'}</td>
						</tr>
						<tr><th>{$dict.cookies.usageColSubtitle}</th><td>{usage.status_subtitle ?? '—'}</td></tr>
						<tr><th>{$dict.cookies.usageColTopupBalance}</th><td>{usage.topup_balance !== null ? fmtNum(usage.topup_balance) : '—'}</td></tr>
						<tr><th>{$dict.cookies.usageColTopupTotal}</th><td>{usage.topup_total !== null ? fmtNum(usage.topup_total) : '—'}</td></tr>
						<tr><th>{$dict.cookies.usageColTopupLabel}</th><td>{usage.topup_row_label ?? '—'}</td></tr>
						{#if usage.note}
							<tr><th>{$dict.cookies.usageColNote}</th><td>{usage.note}</td></tr>
						{/if}
					</tbody>
				</table>
			</div>
		{:else if usageChecked}
			<p class="muted">{$dict.cookies.usageUnknown}</p>
		{/if}
		{#if testChatSnippet}
			<p class="muted" style="white-space: pre-wrap; margin-top: 0.75rem;">{testChatSnippet}</p>
		{/if}
	</div>

	{#if showReplace}
		<div class="card">
			<h2 style="margin-top: 0;">{$dict.cookies.replaceTitle}</h2>
			<p class="muted">
				{$dict.cookies.replaceHint}
			</p>
			<details class="muted">
				<summary>{$dict.common.moreDetails}</summary>
				<p class="muted">{$dict.cookies.replaceMore}</p>
			</details>
			<label for="new-header">{$dict.cookies.newHeaderLabel}</label>
			<textarea
				id="new-header"
				rows="4"
				placeholder={$dict.cookies.headerPlaceholder}
				bind:value={newHeader}
			></textarea>
			<div class="actions" style="margin-top: 0.75rem;">
				<button class="btn" disabled={busy !== ''} onclick={gantiHeader}>
					{busy === 'header' ? $dict.common.saving : $dict.cookies.saveNewHeader}
				</button>
				<button
					disabled={busy !== ''}
					onclick={() => {
						showReplace = false;
						newHeader = '';
					}}>{$dict.common.cancel}</button
				>
			</div>
		</div>
	{/if}

	{#if confirmDelete}
		<ConfirmBar
			message={$dict.cookies.confirmDelete}
			confirmLabel={$dict.cookies.confirmDeleteYes}
			onconfirm={hapus}
			oncancel={() => (confirmDelete = false)}
		/>
	{/if}

	<div class="card">
		<h2 style="margin-top: 0;">{$dict.cookies.metaTitle}</h2>
		<label for="edit-label">{$dict.cookies.labelLabel}</label>
		<input id="edit-label" type="text" bind:value={editLabel} />
		<Toggle
			label={$dict.cookies.guestToggle}
			checked={editGuest}
			onchange={(v) => (editGuest = v)}
		/>
		<div class="actions" style="margin-top: 0.75rem;">
			<button class="btn" disabled={busy !== ''} onclick={simpanMeta}>
				{busy === 'meta' ? $dict.common.saving : $dict.cookies.saveMeta}
			</button>
		</div>
	</div>

	<div class="card">
		<h2 style="margin-top: 0;">{$dict.cookies.affectedTitle}</h2>
		<p class="muted">
			{$dict.cookies.affectedHint}
		</p>
		<details class="muted">
			<summary>{$dict.common.moreDetails}</summary>
			<p class="muted">{$dict.cookies.affectedMore}</p>
		</details>
		<div class="table-wrap">
			<table>
				<thead>
					<tr>
						<th>{$dict.cookies.colEmail}</th>
						<th>{$dict.cookies.colRole}</th>
						<th>{$dict.cookies.colSlot}</th>
						<th>{$dict.cookies.colPinned}</th>
					</tr>
				</thead>
				<tbody>
					{#each affected as a}
						<tr onclick={() => goto(`/pengguna/${a.user_id}`)}>
							<td>{a.email}</td>
							<td><span class="badge badge-{a.role}">{a.role}</span></td>
							<td>{a.slot}</td>
							<td>{a.pinned_conversations}</td>
						</tr>
					{/each}
					{#if affected.length === 0}
						<tr><td colspan="4" class="muted">{$dict.cookies.emptyAffected}</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
	</div>

	<!-- Pengguna yang pernah terhubung (migrasi 0006) — dipisah dari
	     "User yang terdampak": (a) user login yang conversation-nya
	     pernah pin ke cookie ini, (b) tamu anonim (hash device
	     terpotong, tanpa email/IP/isi). -->
	<div class="card">
		<h2 style="margin-top: 0;">{$dict.cookies.everConnectedTitle}</h2>
		<p class="muted">
			{$dict.cookies.everConnectedHint}
		</p>
		<details class="muted">
			<summary>{$dict.common.moreDetails}</summary>
			<p class="muted">{$dict.cookies.everMore}</p>
		</details>
		{#if guestUsersLoading}
			<Skeleton lines={3} />
		{:else if pinnedUsers.length === 0 && guestSeen.length === 0}
			<p class="muted">{$dict.cookies.noUsageNote}</p>
		{:else}
			<h3>{$dict.cookies.everLoginTitle}</h3>
			<div class="table-wrap">
				<table>
					<thead>
						<tr>
							<th>{$dict.cookies.colEmail}</th>
							<th>{$dict.cookies.colRole}</th>
							<th>{$dict.cookies.colPinned}</th>
							<th>{$dict.cookies.colLastUsed}</th>
						</tr>
					</thead>
					<tbody>
						{#each pinnedUsers as u}
							<tr onclick={() => goto(`/pengguna/${u.user_id}`)}>
								<td>{u.email}</td>
								<td><span class="badge badge-{u.role}">{u.role}</span></td>
								<td>{u.pinned_conversations}</td>
								<td>{formatDate(u.last_used)}</td>
							</tr>
						{/each}
						{#if pinnedUsers.length === 0}
							<tr><td colspan="4" class="muted">{$dict.cookies.emptyEverLogin}</td></tr>
						{/if}
					</tbody>
				</table>
			</div>
			<h3 style="margin-top: 1.25rem;">{$dict.cookies.everGuestTitle}</h3>
			<div class="table-wrap">
				<table>
					<thead>
						<tr>
							<th>{$dict.cookies.colDeviceHash}</th>
							<th>{$dict.cookies.colFirstSeen}</th>
							<th>{$dict.cookies.colLastSeen}</th>
							<th>{$dict.cookies.colChats}</th>
						</tr>
					</thead>
					<tbody>
						{#each guestSeen as g}
							<tr>
								<td><code>{g.device_hash_prefix}…</code></td>
								<td>{formatDate(g.first_seen)}</td>
								<td>{formatDate(g.last_seen)}</td>
								<td>{g.chat_count}</td>
							</tr>
						{/each}
						{#if guestSeen.length === 0}
							<tr><td colspan="4" class="muted">{$dict.cookies.emptyEverGuest}</td></tr>
						{/if}
					</tbody>
				</table>
			</div>
		{/if}
	</div>
{/if}
