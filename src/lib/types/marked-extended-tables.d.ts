// marked-extended-tables ships no type declarations. It exports one factory that returns a
// marked extension (see src/lib/markdown.ts).
declare module 'marked-extended-tables' {
	import type { MarkedExtension } from 'marked';
	export default function extendedTables(): MarkedExtension;
}
