<script lang="ts">
	// Skeleton loading (shimmer kaca) — pengganti teks "Memuat" polos.
	// Baris bergantian lebar supaya terasa seperti konten asli.
	interface Props {
		lines?: number;
	}
	let { lines = 3 }: Props = $props();
	const widths = ['92%', '78%', '86%', '64%', '80%'];
</script>

<div class="skeleton" role="status" aria-label="Memuat">
	{#each Array(lines) as _, i (i)}
		<div class="skeleton-line" style="width: {widths[i % widths.length]}"></div>
	{/each}
</div>

<style>
	.skeleton {
		display: flex;
		flex-direction: column;
		gap: 0.6rem;
		padding: 0.5rem 0;
	}
	.skeleton-line {
		height: 0.95rem;
		border-radius: 999px;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur-sm);
		backdrop-filter: var(--glass-blur-sm);
		border: 1px solid var(--glass-border);
		/* Shimmer: gradasi bergerak di atas permukaan kaca. */
		background-image: linear-gradient(
			90deg,
			transparent 0%,
			var(--sidebar-hover) 50%,
			transparent 100%
		);
		background-size: 200% 100%;
		animation: skeleton-shimmer 1.6s linear infinite;
	}
	@keyframes skeleton-shimmer {
		0% {
			background-position: 100% 0;
		}
		100% {
			background-position: -100% 0;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.skeleton-line {
			animation: none;
		}
	}
</style>
