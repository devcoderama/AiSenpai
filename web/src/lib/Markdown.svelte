<script lang="ts">
	// Render markdown DASAR untuk balasan asisten (heading, bold, italic,
	// kode inline/blok, list, tautan, paragraf) — tanpa library berat.
	// Aman: HTML di-escape dulu sebelum markup markdown diterapkan.
	let { content }: { content: string } = $props();

	function escapeHtml(s: string): string {
		return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
	}

	function inline(s: string): string {
		let out = escapeHtml(s);
		out = out.replace(/`([^`\n]+)`/g, '<code>$1</code>');
		out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
		out = out.replace(/(^|[^*])\*([^*\n]+)\*/g, '$1<em>$2</em>');
		out = out.replace(
			/\[([^\]]+)\]\((https?:[^)\s]+)\)/g,
			'<a href="$2" target="_blank" rel="noreferrer">$1</a>'
		);
		return out;
	}

	function render(md: string): string {
		// Blok kode dulu (disimpan terpisah supaya isinya tidak diproses).
		const blocks: string[] = [];
		const text = md.replace(/```(\w*)\n?([\s\S]*?)```/g, (_m, _lang, code: string) => {
			blocks.push(`<pre><code>${escapeHtml(code.replace(/\n$/, ''))}</code></pre>`);
			return `\u0000${blocks.length - 1}\u0000`;
		});
		const lines = text.split('\n');
		let html = '';
		let para: string[] = [];
		const flushPara = () => {
			if (para.length) {
				html += `<p>${inline(para.join(' '))}</p>`;
				para = [];
			}
		};
		let i = 0;
		while (i < lines.length) {
			const line = lines[i];
			const trimmed = line.trim();
			const codeRef = trimmed.match(/^\u0000(\d+)\u0000$/);
			if (codeRef) {
				flushPara();
				html += blocks[+codeRef[1]];
				i++;
				continue;
			}
			const h = line.match(/^(#{1,3})\s+(.*)$/);
			if (h) {
				flushPara();
				html += `<h${h[1].length}>${inline(h[2])}</h${h[1].length}>`;
				i++;
				continue;
			}
			if (/^\s*[-*]\s+/.test(line)) {
				flushPara();
				const items: string[] = [];
				while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
					items.push(lines[i].replace(/^\s*[-*]\s+/, ''));
					i++;
				}
				html += `<ul>${items.map((x) => `<li>${inline(x)}</li>`).join('')}</ul>`;
				continue;
			}
			const olMatch = line.match(/^\s*\d+[.)]\s+(.*)$/);
			if (olMatch) {
				flushPara();
				const items: string[] = [];
				while (i < lines.length) {
					const m = lines[i].match(/^\s*\d+[.)]\s+(.*)$/);
					if (!m) break;
					items.push(m[1]);
					i++;
				}
				html += `<ol>${items.map((x) => `<li>${inline(x)}</li>`).join('')}</ol>`;
				continue;
			}
			if (trimmed === '') {
				flushPara();
				i++;
				continue;
			}
			para.push(trimmed);
			i++;
		}
		flushPara();
		return html;
	}

	let html = $derived(render(content));
</script>

<div class="md">{@html html}</div>

<style>
	.md :global(p) {
		margin: 0 0 0.75rem;
	}
	.md :global(p:last-child) {
		margin-bottom: 0;
	}
	.md :global(h1),
	.md :global(h2),
	.md :global(h3) {
		margin: 1.25rem 0 0.5rem;
		line-height: 1.3;
	}
	.md :global(h1:first-child),
	.md :global(h2:first-child),
	.md :global(h3:first-child) {
		margin-top: 0;
	}
	.md :global(h1) {
		font-size: 1.4rem;
	}
	.md :global(h2) {
		font-size: 1.2rem;
	}
	.md :global(h3) {
		font-size: 1.05rem;
	}
	.md :global(ul),
	.md :global(ol) {
		margin: 0 0 0.75rem;
		padding-left: 1.4rem;
	}
	.md :global(li) {
		margin: 0.25rem 0;
	}
	.md :global(code) {
		font-family:
			ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
		font-size: 0.88em;
	}
	.md :global(pre) {
		background: var(--sidebar-hover);
		border: 1px solid var(--border);
		border-radius: 12px;
		padding: 0.85rem 1rem;
		overflow-x: auto;
		margin: 0 0 0.75rem;
	}
	.md :global(pre code) {
		background: none;
		padding: 0;
	}
</style>
