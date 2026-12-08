<script lang="ts">
	// Ikon terpusat FontAwesome (SVG core, tanpa webfont/CDN — tree-shakeable,
	// bundle hanya berisi ikon yang diimpor di $lib/icons.ts).
	// Pakai: <Icon name="search" /> — ukuran mengikuti font-size konteks
	// (atau prop size), warna mengikuti currentColor.
	import { icon as faIcon } from '@fortawesome/fontawesome-svg-core';
	import { ICONS, type IconName } from '$lib/icons';

	interface Props {
		name: IconName;
		/** Ukuran ikon (CSS font-size, default '1em' = mengikuti konteks). */
		size?: string;
		/** Bila diisi, ikon punya label aksesibel; bila kosong, aria-hidden. */
		label?: string;
		cls?: string;
	}
	let { name, size = '1em', label, cls = '' }: Props = $props();

	let html = $derived(faIcon(ICONS[name]).html[0]);
</script>

<span
	class="fa-icon {cls}"
	style="font-size: {size}"
	role={label ? 'img' : undefined}
	aria-hidden={label ? undefined : 'true'}
	aria-label={label}
>
	{@html html}
</span>

<style>
	.fa-icon {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		flex-shrink: 0;
		line-height: 1;
	}
	/* SVG FontAwesome: lebar/tinggi mengikuti font-size pembungkus. */
	.fa-icon :global(svg) {
		width: 1em;
		height: 1em;
		display: block;
	}
</style>
