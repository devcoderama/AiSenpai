<script lang="ts">
	import { goto } from '$app/navigation';
	import {
		fetchAuditLogs,
		fetchUsage,
		formatDate,
		formatRupiah,
		HttpError,
		type AdminUsage,
		type AuditLog
	} from '$lib/api';
	import { dict, fmtNum, t } from '$lib/i18n';
	import Skeleton from '$lib/Skeleton.svelte';
	import Toggle from '$lib/Toggle.svelte';
	import { onMount } from 'svelte';
	import { fade } from 'svelte/transition';

	let data = $state<AdminUsage | null>(null);
	// Transisi hormati prefers-reduced-motion (durasi 0 bila aktif).
	const reduceMotion =
		typeof window !== 'undefined' &&
		window.matchMedia('(prefers-reduced-motion: reduce)').matches;
	const anim = (ms: number) => (reduceMotion ? 0 : ms);
	let loading = $state(true);
	let error = $state('');

	// Aktivitas terbaru (audit log, 5 terakhir). Gagal memuat = kartu
	// disembunyikan, ringkasan tetap tampil.
	let recent = $state<AuditLog[] | null>(null);

	// Toggle tampil/sembunyi section (ala Tokopay), tersimpan lokal, reversible.
	let showPerRole = $state(true);
	let showPembayaran = $state(true);

	onMount(() => {
		try {
			showPerRole = localStorage.getItem('admin_show_perrole') !== 'off';
			showPembayaran = localStorage.getItem('admin_show_pembayaran') !== 'off';
		} catch {
			// abaikan
		}
		muat();
		muatAktivitas();
	});

	async function muat() {
		loading = true;
		error = '';
		try {
			data = await fetchUsage();
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().dashboard.loadError;
		} finally {
			loading = false;
		}
	}

	async function muatAktivitas() {
		try {
			const res = await fetchAuditLogs({ limit: 5, offset: 0 });
			recent = res.audit_logs;
		} catch {
			recent = null;
		}
	}

	function setPerRole(v: boolean) {
		showPerRole = v;
		try {
			localStorage.setItem('admin_show_perrole', v ? 'on' : 'off');
		} catch {
			// abaikan
		}
	}

	function setPembayaran(v: boolean) {
		showPembayaran = v;
		try {
			localStorage.setItem('admin_show_pembayaran', v ? 'on' : 'off');
		} catch {
			// abaikan
		}
	}
</script>

<svelte:head>
	<title>{$dict.dashboard.title} — AiSenpai {$dict.common.admin}</title>
</svelte:head>

<h1>{$dict.dashboard.title}</h1>
<p class="muted">{$dict.dashboard.weekNote(data?.week_start ?? '')}</p>

{#if loading}
	<div class="stats" aria-hidden="true">
		{#each [1, 2, 3, 4] as i (i)}
			<div class="stat"><Skeleton lines={2} /></div>
		{/each}
	</div>
	<div class="card"><Skeleton lines={3} /></div>
{:else if error}
	<div class="error">{error}</div>
	<div class="actions"><button onclick={muat}>{$dict.common.retry}</button></div>
{:else if data}
	<div class="stats" transition:fade={{ duration: anim(150) }}>
		<div class="stat">
			<div class="num">{fmtNum(data.summary.total_users)}</div>
			<div class="label">{$dict.dashboard.totalUsers}</div>
		</div>
		<div class="stat">
			<div class="num">{fmtNum(data.summary.active_subscriptions)}</div>
			<div class="label">{$dict.dashboard.activeSubs}</div>
		</div>
		<div class="stat">
			<div class="num">{fmtNum(data.summary.payments_paid_count)}</div>
			<div class="label">{$dict.dashboard.paidCount}</div>
		</div>
		<div class="stat">
			<div class="num">{formatRupiah(data.summary.payments_paid_total_idr)}</div>
			<div class="label">{$dict.dashboard.paidTotal}</div>
		</div>
	</div>

	<div class="card">
		<Toggle label={$dict.dashboard.perRole} checked={showPerRole} onchange={setPerRole} />
		{#if showPerRole}
			<div class="table-wrap">
				<table>
					<thead>
						<tr>
							<th>{$dict.dashboard.colRole}</th>
							<th>{$dict.dashboard.colUsers}</th>
							<th>{$dict.dashboard.colTokens}</th>
						</tr>
					</thead>
					<tbody>
						{#each data.by_role as row}
							<tr>
								<td><span class="badge badge-{row.role}">{row.role}</span></td>
								<td>{fmtNum(row.users)}</td>
								<td>{fmtNum(row.total_tokens)}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
			<p class="muted">{$dict.dashboard.perRoleNote}</p>
		{/if}
	</div>

	<div class="card">
		<Toggle
			label={$dict.dashboard.paymentsSummary}
			checked={showPembayaran}
			onchange={setPembayaran}
		/>
		{#if showPembayaran}
			<p>
				{$dict.dashboard.paymentsSummaryText(
					data.summary.payments_paid_count,
					formatRupiah(data.summary.payments_paid_total_idr)
				)}
			</p>
			<div class="actions">
				<a class="btn" href="/pembayaran">{$dict.dashboard.viewPayments}</a>
				<a class="btn btn-ghost" href="/pengguna">{$dict.dashboard.viewUsers}</a>
			</div>
		{/if}
	</div>

	{#if recent !== null}
		<div class="card">
			<h2>{$dict.dashboard.recentActivity}</h2>
			{#if recent.length === 0}
				<p class="muted">{$dict.dashboard.recentEmpty}</p>
			{:else}
				<div class="table-wrap">
					<table>
						<thead>
							<tr>
								<th>{$dict.dashboard.colActor}</th>
								<th>{$dict.dashboard.colAction}</th>
								<th>{$dict.dashboard.colTime}</th>
							</tr>
						</thead>
						<tbody>
							{#each recent as log}
								<tr onclick={() => goto(`/audit/${log.id}`)}>
									<td>{log.actor_email ?? '—'}</td>
									<td>{log.action}</td>
									<td>{formatDate(log.created_at)}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
			<div class="actions">
				<a class="btn btn-ghost" href="/audit">{$dict.dashboard.viewAudit}</a>
			</div>
		</div>
	{/if}
{/if}
