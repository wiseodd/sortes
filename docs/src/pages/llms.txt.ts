import type { APIRoute } from 'astro';
import { pages } from '../llms';

const REPO = 'https://github.com/wiseodd/sortes';

export const GET: APIRoute = async ({ site }) => {
	const base = site!.href.replace(/\/$/, '');
	const links = (await pages()).map(
		(e) => `- [${e.data.title}](${base}/${e.id}.md): ${e.data.description}`,
	);
	const text = [
		'# sortes',
		'',
		'> Question banks in Typst, sampled into exams with balanced versions.',
		'',
		'## Docs',
		'',
		...links,
		'',
		'## Example',
		'',
		`- [bank.typ](${REPO}/raw/main/templates/bank.typ): the example bank that \`sortes init\` writes`,
		`- [midterm.typ](${REPO}/raw/main/templates/midterm.typ): the example exam that \`sortes term\` writes`,
		'',
	].join('\n');

	return new Response(text, { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
};
