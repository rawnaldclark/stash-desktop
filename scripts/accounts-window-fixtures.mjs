#!/usr/bin/env node
// Test songs for the accounts window's captures and e2e (plan A4 step 9): made-up albums with generated covers (ffmpeg gradients and a title), short sine tones,
// in two scratch libraries (A: this computer, B: another computer). Nothing comes from anyone's real library.
// Windows (the covers' title font is Segoe UI Bold); ffmpeg on PATH.
//   STASHD=<stashd.exe> OUT=<scratch folder> node scripts/accounts-window-fixtures.mjs
import { spawnSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

const { STASHD, OUT } = process.env;
if (!STASHD || !OUT) throw new Error('STASHD and OUT');
const FONT = "fontfile='C\\:/Windows/Fonts/segoeuib.ttf'";

// [album, artist, colours, gradient type, title placement, songs]
const ALBUMS = [
	['Night Drive', 'Neon Harbor', ['0xff3d6e', '0x2b1055', '0xffb347'], 'radial', 'bl', ['City Lights', 'Overpass']],
	['Low Tide', 'Marine Saints', ['0x0f9b8e', '0x1a2a6c'], 'linear', 'c', ['Undertow']],
	['Paper Moons', 'Ada Vale', ['0xf6d365', '0xfda085', '0x7f2b82'], 'circular', 'tl', ['Paper Moons', 'Slow Orbit']],
	['Glasshouse', 'The Quiet Hours', ['0xa1c4fd', '0xc2e9fb', '0x3a3f9e'], 'spiral', 'bl', ['Glasshouse']],
	['Ember', 'Kilns', ['0xff512f', '0x2b0a0a', '0xf09819'], 'radial', 'c', ['Ember', 'Ash Season']],
	['Northbound', 'Juniper Coast', ['0x43cea2', '0x185a9d'], 'linear', 'tl', ['Northbound']],
	['Velvet Static', 'Mira Okafor', ['0x8e2de2', '0x4a00e0', '0xff6a88'], 'square', 'bl', ['Velvet Static', 'Afterglow']],
	['Salt & Cedar', 'Hollow Pines', ['0xd4a373', '0x283618', '0xfefae0'], 'linear', 'c', ['Cedar Smoke']],
	['Prism Season', 'Lumen Kids', ['0x00c6ff', '0xff00cc', '0x333399'], 'spiral', 'tl', ['Prism Season']],
	['Blue Hour', 'Sora Lane', ['0x1e3c72', '0x2a5298', '0xe0eafc'], 'circular', 'bl', ['Blue Hour', 'Streetlamp']],
	['Copper Sky', 'Desert Radio', ['0xb79891', '0x94716b', '0xf8b500'], 'radial', 'c', ['Copper Sky']],
	['Fern Light', 'Wren & Wilder', ['0x56ab2f', '0xa8e063', '0x134e5e'], 'square', 'tl', ['Fern Light']],
	// the other computer's
	['Harbour Lights', 'Saltwater Choir', ['0x0b486b', '0xf56217'], 'linear', 'bl', ['Harbour Lights', 'Lighthouse Keeper']],
	['Midnight Bloom', 'Iris Novak', ['0x41295a', '0x2f0743', '0xff9a9e'], 'radial', 'c', ['Midnight Bloom']],
	['Golden Static', 'The Long Weekend', ['0xf7971e', '0xffd200', '0x5f2c82'], 'spiral', 'tl', ['Golden Static', 'Sunday Drive']],
	['Polar', 'Aurora Fields', ['0x00b09b', '0x96c93d', '0x0f2027'], 'circular', 'bl', ['Polar']]
];

const run = (args) => {
	const r = spawnSync('ffmpeg', ['-hide_banner', '-loglevel', 'error', '-y', ...args], { encoding: 'utf8' });
	if (r.status !== 0) throw new Error(`ffmpeg ${args.join(' ')}\n${r.stderr}`);
};

function cover(file, [album, , colours, type, at], seed) {
	const cs = colours.map((c, i) => `c${i}=${c}`).join(':');
	const pos = at === 'c' ? 'x=(w-tw)/2:y=(h-th)/2' : at === 'tl' ? 'x=30:y=34' : 'x=30:y=h-th-36';
	const title = album.replace(/&/g, 'and').toUpperCase().replace(/'/g, '');
	const box = seed % 3 === 0 ? ',drawbox=x=24:y=24:w=iw-48:h=ih-48:color=white@0.55:t=3' : '';
	run([
		'-f', 'lavfi', '-i',
		`gradients=s=500x500:${cs}:nb_colors=${colours.length}:type=${type}:seed=${seed}:speed=0:d=1${box},drawtext=${FONT}:text='${title}':fontcolor=white@0.94:fontsize=${title.length > 12 ? 34 : 42}:${pos}:shadowcolor=black@0.35:shadowx=0:shadowy=2`,
		'-frames:v', '1', '-q:v', '3', file
	]);
}

function song(file, art, title, artist, album, n, secs) {
	run([
		'-f', 'lavfi', '-i', `sine=frequency=${220 + n * 37}:duration=${secs}`, '-i', art,
		'-map', '0:a', '-map', '1:v', '-c:a', 'libmp3lame', '-b:a', '48k', '-c:v', 'copy', '-id3v2_version', '3',
		'-disposition:v', 'attached_pic', '-metadata', `title=${title}`, '-metadata', `artist=${artist}`, '-metadata', `album=${album}`,
		'-metadata', `track=${n}`, file
	]);
}

function library(tag, albums) {
	const dir = join(OUT, tag);
	rmSync(dir, { recursive: true, force: true });
	for (const d of ['songs', 'Music', 'covers']) mkdirSync(join(dir, d), { recursive: true });
	let n = 0;
	for (const [i, a] of albums.entries()) {
		const art = join(dir, 'covers', `c${i}.jpg`);
		cover(art, a, i * 7 + tag.length);
		for (const [k, t] of a[5].entries()) {
			n++;
			song(join(dir, 'songs', `${String(n).padStart(2, '0')} ${t}.mp3`), art, t, a[1], a[0], k + 1, 24 + ((n * 13) % 170));
		}
	}
	const db = join(dir, 'library.db');
	const made = spawnSync(STASHD, ['scan', '--db', db, join(dir, 'songs')], { encoding: 'utf8' });
	if (made.status !== 0) throw new Error(`scan: ${made.stderr}`);
	const lib = new DatabaseSync(db);
	const set = lib.prepare('INSERT INTO settings(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value');
	set.run('downloads.folder', join(dir, 'Music')); // before the first start: nothing lands anywhere else
	set.run('mode', 'everything'); // past "Bring in your music"
	const count = lib.prepare('SELECT COUNT(*) AS n FROM tracks').get().n;
	lib.close();
	console.log(`${tag}: ${n} songs, ${count} in the library`);
}

library('pc-a', ALBUMS.slice(0, 12));
library('pc-b', ALBUMS.slice(12));
