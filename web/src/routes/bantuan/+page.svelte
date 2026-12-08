<script lang="ts">
	import Icon from '$lib/Icon.svelte';
	import { dict } from '$lib/i18n';
</script>

<svelte:head>
	<title>{$dict.help.title}</title>
</svelte:head>

<div class="container narrow">
	<p><a href="/"><Icon name="arrow-left" /> {$dict.common.back}</a></p>
	<h1>{$dict.help.heading}</h1>
	<p class="muted">{$dict.help.intro}</p>
	{#each $dict.help.faqs as f (f.q)}
		<details class="card faq">
			<summary>{f.q}</summary>
			<p class="muted">{f.a}</p>
		</details>
	{/each}
</div>

<style>
	.narrow {
		max-width: 680px;
		display: flex;
		flex-direction: column;
		gap: 0.75rem;
	}
	.faq summary {
		cursor: pointer;
		font-weight: 600;
	}
	.faq p {
		margin: 0.6rem 0 0;
	}
</style>
