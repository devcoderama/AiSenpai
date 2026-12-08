<script lang="ts">
	import Icon from '$lib/Icon.svelte';
	import { dict } from '$lib/i18n';
</script>

<svelte:head>
	<title>{$dict.terms.title}</title>
</svelte:head>

<div class="container narrow">
	<p><a href="/"><Icon name="arrow-left" /> {$dict.common.back}</a></p>
	<h1>{$dict.terms.heading}</h1>
	<p class="muted small">{$dict.terms.updated}</p>
	{#each $dict.terms.paragraphs as p (p)}
		<p>{p}</p>
	{/each}
</div>

<style>
	.narrow {
		max-width: 680px;
	}
</style>
