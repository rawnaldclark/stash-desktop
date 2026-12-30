import { describe, expect, it } from 'vitest';
import type { LibraryItem } from '../identity';
import { byWords, channelArtist, FILTERED_ALBUMS, mergeAlbums, mergeSongs, mergeTubeAlbums, nameMatch, pickTop, rankAlbums, rankArtists, rankSongs, relevance, relevanceWords, tierOf, typedWords, uploadRow, videoFrame, type RankedArtist } from './rank';
import type { SearchAlbum, SearchArtist, SearchSection } from './search';

const lib = (id: string, name: string, more: Partial<RankedArtist> = {}): RankedArtist => ({ sourceId: 'library', id, name, ...more });
const yt = (id: string, name: string): SearchArtist => ({ sourceId: 'youtube', id, name, artwork: [{ url: 'https://lh3.googleusercontent.com/x' }] });
const album = (sourceId: string, id: string, title: string, artist: string): SearchAlbum => ({ sourceId, id, title, artist });
const inLibrary = (a: { sourceId: string }) => a.sourceId === 'library';
const song = (key: string): LibraryItem => ({ key, title: key, artist: 'x', refs: {}, addedAt: 0 }) as LibraryItem;

describe('nameMatch', () => {
	it('grades how well a name answers what was typed', () => {
		expect(nameMatch('John Frusciante', 'john frusciante')).toBe(3);
		expect(nameMatch('The Lanterns', 'lanterns')).toBe(3);
		expect(nameMatch('John Frusciante', 'frusciante')).toBe(2);
		expect(nameMatch('John Frusciante', 'Frusciante John')).toBe(2);
		expect(nameMatch('John Frusciante', 'frusc')).toBe(1);
		expect(nameMatch('John Frusciante', 'john fru')).toBe(1);
		expect(nameMatch('Björk', 'bjork')).toBe(3);
	});
	it('does not take a name the words do not make', () => {
		expect(nameMatch('John Frusciante', 'fr')).toBe(0); // too short to be the start of a word
		expect(nameMatch('John Frusciante', 'john mayer')).toBe(0);
		expect(nameMatch('John Frusciante', 'usciante')).toBe(0);
		expect(nameMatch('John Frusciante', 'joh frusciante')).toBe(0); // only the last word may be unfinished
		expect(nameMatch('John', 'john john')).toBe(0);
		expect(nameMatch('', 'x')).toBe(0);
		expect(nameMatch('x', '')).toBe(0);
	});
});

describe('what an upload is', () => {
	it('is a frame of a video, on no album', () => {
		expect(videoFrame('https://i.ytimg.com/vi/5am336bqIHQ/maxresdefault.jpg')).toBe(true);
		expect(videoFrame('https://i9.ytimg.com/vi_webp/abc/hq.webp')).toBe(true);
		expect(videoFrame('https://lh3.googleusercontent.com/abc=w544')).toBe(false);
		expect(videoFrame('https://notytimg.com/vi/abc')).toBe(false);
		expect(videoFrame(null)).toBe(false);
		expect(uploadRow({ album_id: null, art: 'https://i.ytimg.com/vi/a/1.jpg' })).toBe(true);
		expect(uploadRow({ album_id: 4, art: 'https://i.ytimg.com/vi/a/1.jpg' })).toBe(false);
		expect(uploadRow({ album_id: null, art: 'https://lastfm.freetls.fastly.net/i/u/1.jpg' })).toBe(false);
		expect(channelArtist({ albums: 0, art: 'https://i.ytimg.com/vi/a/1.jpg' })).toBe(true);
		expect(channelArtist({ albums: 2, art: 'https://i.ytimg.com/vi/a/1.jpg' })).toBe(false);
	});
});

describe('rankArtists', () => {
	const mine = [
		lib('1', 'Frusciante World', { channel: true }),
		lib('2', 'FruscianteIsolated', { channel: true }),
		lib('3', 'John Frusciante'),
		lib('4', 'John Frusciante, Josh Klinghoffer'),
		lib('5', 'Trickfinger, John Frusciante')
	];
	it('puts the artist first, once, and leaves the channels out', () => {
		const got = rankArtists(mine, [yt('UCr', 'Red Hot Chili Peppers'), yt('UCk', 'Josh Klinghoffer')], 'frusciante', yt('UCj', 'John Frusciante'));
		expect(got.map((a) => a.name)).toEqual(['John Frusciante', 'Red Hot Chili Peppers', 'Josh Klinghoffer']);
		// The library's card, with the catalogue's picture.
		expect(got[0].sourceId).toBe('library');
		expect(got[0].artwork).toEqual([{ url: 'https://lh3.googleusercontent.com/x' }]);
	});
	it('keeps a list of artists when none of them is shown alone, or when the list is what was typed', () => {
		expect(rankArtists([mine[3], mine[4]], [], 'frusciante').map((a) => a.id)).toEqual(['5', '4']);
		expect(rankArtists(mine, [], 'trickfinger, john frusciante').map((a) => a.id)[0]).toBe('5');
		expect(rankArtists([lib('1', 'Tyler, The Creator')], [yt('UCt', 'Tyler, The Creator')], 'tyler').map((a) => a.name)).toEqual(['Tyler, The Creator']);
		// A list with a listed artist inside it goes, whatever the commas split it into; an artist the catalogue lists stays.
		expect(rankArtists([lib('1', 'Tyler'), lib('2', 'Tyler, The Creator'), lib('3', 'YG, Tyler, The Creator')], [yt('UCt', 'Tyler, The Creator')], 'tyler').map((a) => a.id)).toEqual(['1', '2']);
	});
	it('keeps a channel when nobody else is found, or when its name is what was typed', () => {
		expect(rankArtists([mine[0], mine[1]], [], 'frusciante').map((a) => a.name)).toEqual(['Frusciante World', 'FruscianteIsolated']);
		expect(rankArtists(mine, [], 'frusciante world').map((a) => a.name)[0]).toBe('Frusciante World');
	});
	it('takes a library name the catalogue knows as an artist for one', () => {
		const got = rankArtists([lib('9', 'Momma', { channel: true }), lib('3', 'Momma Said')], [yt('UCm', 'Momma')], 'momma');
		expect(got.map((a) => `${a.name}:${a.channel ? 'channel' : 'artist'}`)).toEqual(['Momma:artist', 'Momma Said:artist']);
	});
	it('leads with the artist the catalogue put first, spelled as the catalogue spells it', () => {
		const got = rankArtists([lib('1', 'Kendrick'), lib('2', 'Bjork')], [yt('UCe', 'Eddie Kendricks')], 'kendrick', yt('UCk', 'Kendrick Lamar'));
		expect(got.map((a) => a.name)).toEqual(['Kendrick Lamar', 'Kendrick', 'Eddie Kendricks', 'Bjork']);
		expect(rankArtists([lib('2', 'Bjork')], [], 'bjork', yt('UCb', 'Björk')).map((a) => `${a.sourceId}:${a.name}`)).toEqual(['library:Björk']);
		// A first artist the words do not name does not lead.
		expect(rankArtists([lib('1', 'Under The Bridge')], [], 'under the bridge', yt('UCr', 'Red Hot Chili Peppers')).map((a) => a.id)).toEqual(['1', 'UCr']);
	});
	it('does not change the order it was given when nothing tells two apart', () => {
		expect(rankArtists([lib('1', 'A One'), lib('2', 'A Two')], [yt('3', 'A Three')], 'zzz').map((a) => a.id)).toEqual(['1', '2', '3']);
	});
});

describe('mergeAlbums', () => {
	it('lists an album the library and the catalogue both have once', () => {
		const got = mergeAlbums([album('library', '1', 'Curtains', 'John Frusciante')], [album('youtube', 'M1', 'Curtains', 'John Frusciante'), album('youtube', 'M2', 'The Empyrean', 'John Frusciante'), album('youtube', 'M3', 'Curtains', 'Somebody Else')]);
		expect(got.map((a) => `${a.sourceId}:${a.title}`)).toEqual(['library:Curtains', 'youtube:The Empyrean', 'youtube:Curtains']);
	});
	it('tells albums named with signs alone apart, also in YouTube Music’s own list and for the card at the top', () => {
		const signs = ['+', '=', '÷', '×'];
		const yts = signs.map((s) => album('youtube', s, s, 'Ed Sheeran'));
		const deluxe = ['÷ (Deluxe)', '- (Deluxe)', '÷', '-'];
		expect(mergeTubeAlbums([], deluxe.map((s) => album('youtube', s, s, 'Ed Sheeran'))).map((a) => a.title)).toEqual(deluxe);
		expect(mergeAlbums([album('library', '1', 'x (Deluxe)', 'Ed Sheeran')], [album('youtube', 'M', '× (Deluxe)', 'Ed Sheeran')])).toHaveLength(1); // catalogues write either
		const mine = [album('library', '1', '=', 'Ed Sheeran')];
		expect(mergeTubeAlbums(yts.slice(0, 1), yts).map((a) => a.title)).toEqual(signs);
		expect(mergeAlbums(mine, yts).map((a) => `${a.sourceId}:${a.title}`)).toEqual(['library:=', 'youtube:+', 'youtube:÷', 'youtube:×']);
		expect(rankAlbums(mine, yts, 'ed sheeran').map((a) => a.title).sort()).toEqual([...signs].sort());
		const top = (first: SearchAlbum) => pickTop('ed sheeran', [], mine, { firstAlbum: first }, inLibrary, byWords);
		expect(top(yts[1]!)).toMatchObject({ album: { sourceId: 'library' } });
		expect(top(yts[2]!)).toMatchObject({ album: { sourceId: 'youtube', title: '÷' } });
	});
});

describe('pickTop', () => {
	const artists = rankArtists([lib('1', 'Frusciante World', { channel: true }), lib('3', 'John Frusciante')], [], 'frusciante', yt('UCj', 'John Frusciante'));
	it('takes what the catalogue puts first when the typed words name it', () => {
		const pick = pickTop('frusciante', artists, [], { firstArtist: yt('UCj', 'John Frusciante') }, inLibrary);
		expect(pick).toMatchObject({ kind: 'artist', artist: { sourceId: 'library', id: '3' } });
		expect(pickTop('frusc', artists, [], { firstArtist: yt('UCj', 'John Frusciante') }, inLibrary).kind).toBe('artist');
	});
	it('does not take a card about something else', () => {
		expect(pickTop('under the bridge', [], [], { firstArtist: yt('UCr', 'Red Hot Chili Peppers') }, inLibrary)).toEqual({ kind: 'track' });
	});
	it('takes the catalogue artist itself when the library has none of that name', () => {
		const pick = pickTop('radiohead', rankArtists([], [], 'radiohead', yt('UCx', 'Radiohead')), [], { firstArtist: yt('UCx', 'Radiohead') }, inLibrary);
		expect(pick).toMatchObject({ kind: 'artist', artist: { sourceId: 'youtube', id: 'UCx' } });
	});
	it('puts a name typed in full first, the library before the catalogue', () => {
		const all = rankArtists([lib('7', 'Curtains')], [], 'curtains');
		expect(pickTop('curtains', all, [album('library', '1', 'Curtains', 'John Frusciante')], { firstAlbum: album('youtube', 'M', 'Curtains', 'John Frusciante') }, inLibrary)).toMatchObject({ kind: 'artist', artist: { id: '7' } });
		expect(pickTop('curtains', [], [album('library', '1', 'Curtains', 'John Frusciante')], {}, inLibrary)).toMatchObject({ kind: 'album', album: { id: '1' } });
	});
	it('takes the album the catalogue puts first, as the library has it when it does', () => {
		const first = album('youtube', 'M', 'The Dark Side of the Moon', 'Pink Floyd');
		expect(pickTop('dark side', [], [], { firstAlbum: first }, inLibrary)).toMatchObject({ kind: 'album', album: { sourceId: 'youtube' } });
		expect(pickTop('dark side', [], [album('library', '5', 'The Dark Side Of The Moon', 'Pink Floyd')], { firstAlbum: first }, inLibrary)).toMatchObject({ kind: 'album', album: { sourceId: 'library', id: '5' } });
	});
	it('with no catalogue, takes the library artist the words name, never a channel', () => {
		expect(pickTop('frusciante', artists, [], null, inLibrary)).toMatchObject({ kind: 'artist', artist: { id: '3' } });
		expect(pickTop('frusc', artists, [], null, inLibrary)).toEqual({ kind: 'track' }); // an unfinished word is not enough without a catalogue
		expect(pickTop('frusciante', rankArtists([lib('1', 'Frusciante World', { channel: true })], [], 'frusciante'), [], null, inLibrary)).toEqual({ kind: 'track' });
	});
	it('while a catalogue is still being asked, only a name typed in full is taken', () => {
		expect(pickTop('frusciante', artists, [], {}, inLibrary)).toEqual({ kind: 'track' });
		expect(pickTop('john frusciante', artists, [], {}, inLibrary).kind).toBe('artist');
	});
	it('is the first song for nothing typed', () => {
		expect(pickTop('  ', artists, [], null, inLibrary)).toEqual({ kind: 'track' });
	});
});

describe('mergeSongs', () => {
	const sections: SearchSection[] = [
		{ sourceId: 'library', name: 'Your library', items: [song('up1'), song('up2'), song('mine1'), song('up3')] },
		{ sourceId: 'youtube', name: 'YouTube Music', items: [song('yt1'), song('yt2'), song('mine1')] }
	];
	const lesser = (it: LibraryItem) => it.key.startsWith('up');
	it('puts the catalogue songs before somebody\'s uploads', () => {
		expect(mergeSongs(sections, lesser).map((s) => s.key)).toEqual(['mine1', 'yt1', 'yt2', 'up1', 'up2', 'up3']);
	});
	it('fills the list with songs before any upload', () => {
		expect(mergeSongs(sections, lesser, 2).map((s) => s.key)).toEqual(['mine1', 'yt1']);
		expect(mergeSongs(sections, lesser, 4).map((s) => s.key)).toEqual(['mine1', 'yt1', 'yt2', 'up1']);
	});
	it('puts the songs of the artist at the top first, then the songs they are on', () => {
		const by = (key: string, artist: string, title = key): LibraryItem => ({ ...song(key), artist, title });
		const mixed: SearchSection[] = [
			{ sourceId: 'library', name: 'Your library', items: [by('a', 'Ab-Soul', 'Illuminate (feat. Kendrick Lamar)'), by('up', 'Kendrick Lamar'), by('b', 'Kendrick Lamar')] },
			{ sourceId: 'youtube', name: 'YouTube Music', items: [by('c', 'Eddie Kendricks'), by('d', 'Kendrick Lamar & SZA'), by('e', 'KENDRICK LAMAR')] }
		];
		expect(mergeSongs(mixed, lesser, 10, 'Kendrick Lamar').map((s) => s.key)).toEqual(['b', 'e', 'd', 'a', 'c', 'up']);
		// Their own songs are found past where a plain merge would have stopped.
		expect(mergeSongs(mixed, lesser, 2, 'Kendrick Lamar').map((s) => s.key)).toEqual(['b', 'e']);
	});
	it('is the plain merge when nothing is an upload', () => {
		expect(mergeSongs(sections, () => false).map((s) => s.key)).toEqual(['up1', 'yt1', 'up2', 'yt2', 'mine1', 'up3']);
	});
});

// ------------------------------------------------------------------------------------------------ relevance (YouTube Music as the catalogue)

const tierFor = (typed: string, name: string, others: string[] = []) => tierOf(relevance(typedWords(typed), name, others));

describe('relevance', () => {
	it('reads case, accents, letters with no accent, apostrophes and dots alike', () => {
		expect(tierFor('bjork', 'Björk')).toBe(3);
		expect(tierFor('BJÖRK', 'bjork')).toBe(3);
		expect(tierFor('mo', 'MØ')).toBe(3);
		expect(tierFor('strasse', 'Straße')).toBe(3);
		expect(tierFor('agaetis byrjun', 'Ágætis byrjun')).toBe(3);
		expect(tierFor('dont stop me now', "Don't Stop Me Now")).toBe(3);
		expect(tierFor('don’t stop me now', "Don't Stop Me Now")).toBe(3);
		expect(tierFor('guns n roses', "Guns N' Roses")).toBe(3);
		expect(tierFor('rem', 'R.E.M.')).toBe(3);
		expect(tierFor('r.e.m.', 'R.E.M.')).toBe(3);
		expect(tierFor('ac dc', 'AC/DC')).toBe(3);
		expect(tierFor('acdc', 'AC/DC')).toBe(2); // the joined-up name is one of its words, not the name as typed
		expect(tierFor('jayz', 'Jay-Z')).toBe(2);
	});
	it('reads "&" as "and", and never needs the/a/an/and/of', () => {
		expect(tierFor('simon and garfunkel', 'Simon & Garfunkel')).toBe(3);
		expect(tierFor('simon & garfunkel', 'Simon and Garfunkel')).toBe(3);
		expect(tierFor('simon garfunkel', 'Simon & Garfunkel')).toBe(3);
		expect(tierFor('beatles', 'The Beatles')).toBe(3);
		expect(tierFor('dark side moon', 'The Dark Side of the Moon')).toBe(3);
		expect(tierFor('love poetry revolution', 'Love, Poetry And Revolution')).toBe(3);
		// A query of nothing but those keeps them.
		expect(typedWords('The The').words).toEqual(['the', 'the']);
		expect(tierFor('the the', 'The The')).toBe(3);
		expect(tierFor('the', 'Abbey Road')).toBe(0);
	});
	it('takes a name before its bracket, " - " or colon as the name typed', () => {
		expect(tierFor('hey jude', 'Hey Jude - Remastered 2015')).toBe(3);
		expect(tierFor('love poetry and revolution', 'Love, Poetry And Revolution: A Journey Through The British Psychedelic And Underground Scene 1966 To 1972')).toBe(3);
		expect(tierFor('kind of blue', 'Kind Of Blue (Legacy Edition)')).toBe(3);
		expect(tierFor('journey through', 'Love, Poetry And Revolution: A Journey Through The British Psychedelic')).toBe(2);
		expect(tierFor('untitled', '(Untitled)')).toBe(3);
	});
	it('counts the artist and the album with the name', () => {
		expect(tierFor('blinding lights the weeknd', 'Blinding Lights', ['The Weeknd'])).toBe(3);
		expect(tierFor('the weeknd blinding lights', 'Blinding Lights', ['The Weeknd'])).toBe(3);
		expect(tierFor('weeknd blinding', 'Blinding Lights', ['The Weeknd'])).toBe(2);
		expect(tierFor('revolution', 'Track 3', ['Somebody', 'Love, Poetry And Revolution'])).toBe(2);
		expect(tierFor('lights weeknd starboy', 'Blinding Lights', ['The Weeknd'])).toBe(0);
		expect(relevance(typedWords('lights weeknd starboy'), 'Blinding Lights', ['The Weeknd'])).toMatchObject({ found: 2, wanted: 3 });
	});
	it('takes the last word unfinished from three letters on, and only the last', () => {
		expect(tierFor('radioh', 'Radiohead')).toBe(1);
		expect(tierFor('ok comp', 'OK Computer')).toBe(1);
		expect(tierFor('ra', 'Radiohead')).toBe(0);
		expect(tierFor('radioh ok', 'OK Computer', ['Radiohead'])).toBe(0);
		expect(tierFor('love poetry and revol', 'Love, Poetry And Revolution')).toBe(1);
	});
	it('needs every word once: a word typed twice is two words', () => {
		expect(tierFor('john john', 'John')).toBe(0);
		expect(tierFor('', 'John')).toBe(0);
		expect(tierFor('john', '')).toBe(0);
		expect(relevanceWords(' Love,  Poetry & Revolution! ')).toEqual(['love', 'poetry', 'and', 'revolution']);
	});
});

describe('rankAlbums, on a broad drawn set of searches', () => {
	type Case = { typed: string; mine?: [string, string][]; theirs: [string, string][]; first?: string; kept?: string[]; dropped?: string[] };
	const VA = 'Various Artists';
	const LPR = 'Love, Poetry And Revolution: A Journey Through The British Psychedelic And Underground Scene 1966 To 1972';
	const NUGGETS = 'Nuggets: Original Artyfacts from the First Psychedelic Era, 1965-1968';
	const STAX = 'The Complete Stax/Volt Singles: 1959-1968';
	const cases: Case[] = [
		// The owner's compilation, typed several ways: it leads, and albums sharing one of its words go.
		{ typed: 'love poetry and revolution', theirs: [['Love', 'The Cult'], ['Poetry', 'Somebody'], ['Revolution', 'Another'], [LPR, VA], ['Love Revolution', 'A Band']], first: LPR, kept: ['Love Revolution'], dropped: ['Love', 'Poetry', 'Revolution'] },
		{ typed: 'love poetry revolution', theirs: [['Love', 'The Cult'], [LPR, VA]], first: LPR, dropped: ['Love'] },
		{ typed: 'Love, Poetry & Revolution', theirs: [['Revolution', 'Another'], [LPR, VA]], first: LPR, dropped: ['Revolution'] },
		{ typed: 'love poetry and revol', theirs: [['Love', 'The Cult'], [LPR, VA]], first: LPR, dropped: ['Love'] },
		{ typed: 'love poetry and revolution various artists', theirs: [['Love', 'The Cult'], [LPR, VA], ['Now 100', VA]], first: LPR, dropped: ['Now 100', 'Love'] },
		// A library album is never left out: one that shares a word only goes down the row, below the catalogue's better ones.
		{ typed: 'love poetry and revolution', mine: [['Revolution Radio', 'Green Day']], theirs: [[LPR, VA], ['Love', 'The Cult']], first: LPR, kept: ['Revolution Radio'], dropped: ['Love'] },
		{ typed: 'pink floyd dark side', mine: [['Rumours', 'Fleetwood Mac'], ['Side B', 'Lone']], theirs: [['The Dark Side of the Moon', 'Pink Floyd'], ['Wish You Were Here', 'Pink Floyd'], ['Side C', 'Lone']], first: 'The Dark Side of the Moon', kept: ['Rumours', 'Side B', 'Wish You Were Here'], dropped: ['Side C'] },
		{ typed: 'kind of blue', mine: [['Blue Lines', 'Massive Attack'], ['Kind of Blue', 'Miles Davis']], theirs: [['Kind of Blue', 'Miles Davis'], ['Red', 'Taylor Swift']], first: 'Kind of Blue', kept: ['Blue Lines'], dropped: ['Red'] },
		// Box sets with long subtitles.
		{ typed: 'nuggets original artyfacts', theirs: [['Nuggets II', VA], ['Artyfacts', 'Somebody'], [NUGGETS, VA], ['Original', 'Another']], first: NUGGETS, dropped: ['Nuggets II', 'Artyfacts', 'Original'] },
		{ typed: 'nuggets', theirs: [['Pebbles', VA], [NUGGETS, VA], ['Nuggets II', VA]], first: NUGGETS, kept: ['Nuggets II'], dropped: ['Pebbles'] },
		{ typed: 'the complete stax volt singles', theirs: [['Stax Classics', VA], ['Singles', 'Soft Cell'], [STAX, VA]], first: STAX, dropped: ['Stax Classics', 'Singles'] },
		{ typed: 'stax volt', theirs: [['Stax Classics', VA], [STAX, VA]], first: STAX, kept: ['Stax Classics'] },
		// Album titles, whole and in part.
		{ typed: 'dark side of the moon', theirs: [['Dark Side', 'Somebody'], ['Moon Safari', 'Air'], ['The Dark Side of the Moon', 'Pink Floyd']], first: 'The Dark Side of the Moon', kept: ['Dark Side'], dropped: ['Moon Safari'] },
		{ typed: 'dark side', theirs: [['Darkness', 'X'], ['The Dark Side of the Moon', 'Pink Floyd'], ['Dark Side', 'Somebody']], first: 'Dark Side', kept: ['The Dark Side of the Moon'], dropped: ['Darkness'] },
		{ typed: 'abbey road', theirs: [['Let It Be', 'The Beatles'], ['Abbey Road (Super Deluxe Edition)', 'The Beatles'], ['Abbey Road', 'The Beatles']], first: 'Abbey Road (Super Deluxe Edition)', kept: ['Abbey Road', 'Let It Be'] },
		{ typed: 'kind of blue', theirs: [['Blue', 'Joni Mitchell'], ['Kind of Blue', 'Miles Davis'], ['Kind Of Blue (Legacy Edition)', 'Miles Davis']], first: 'Kind of Blue', kept: ['Kind Of Blue (Legacy Edition)', 'Blue'] },
		{ typed: 'kind of blue legacy', theirs: [['Kind of Blue', 'Miles Davis'], ['Kind Of Blue (Legacy Edition)', 'Miles Davis'], ['Legacy', 'Somebody']], first: 'Kind Of Blue (Legacy Edition)', kept: ['Kind of Blue'], dropped: ['Legacy'] },
		{ typed: 'in rainbows', theirs: [['Rainbows', 'X'], ['In Rainbows', 'Radiohead'], ['Rainbow', 'Kesha']], first: 'In Rainbows', kept: ['Rainbows'], dropped: ['Rainbow'] },
		{ typed: 'ok comp', theirs: [['OK', 'X'], ['OK Computer', 'Radiohead'], ['Computer World', 'Kraftwerk']], first: 'OK Computer', kept: ['OK'] },
		// One word.
		{ typed: 'blue', theirs: [['Red', 'Taylor Swift'], ['Kind of Blue', 'Miles Davis'], ['Blue', 'Joni Mitchell'], ['Blue Train', 'John Coltrane']], first: 'Blue', kept: ['Kind of Blue', 'Blue Train'], dropped: ['Red'] },
		{ typed: 'radioh', theirs: [['Radio', 'X'], ['OK Computer', 'Radiohead'], ['Kid A', 'Radiohead']], first: 'OK Computer', kept: ['Kid A'], dropped: ['Radio'] },
		// Artist names: all their albums, in the catalogue's order.
		{ typed: 'radiohead', theirs: [['OK Computer', 'Radiohead'], ['Kid A', 'Radiohead'], ['Radiohead Tribute', VA], ['Head', 'X']], first: 'OK Computer', kept: ['Kid A', 'Radiohead Tribute'], dropped: ['Head'] },
		{ typed: 'the beatles', theirs: [['Abbey Road', 'The Beatles'], ['The Beatles (White Album)', 'The Beatles'], ['Beatles Songs', 'A Tribute Band']], first: 'The Beatles (White Album)', kept: ['Abbey Road', 'Beatles Songs'] },
		{ typed: 'simon and garfunkel', theirs: [['Simon', 'X'], ['Bookends', 'Simon & Garfunkel'], ['The Graduate', 'Simon & Garfunkel']], first: 'Bookends', kept: ['The Graduate', 'Simon'] },
		// Artist and album, either way round; accents and "&".
		{ typed: 'pink floyd dark side', theirs: [['Wish You Were Here', 'Pink Floyd'], ['The Dark Side of the Moon', 'Pink Floyd'], ['Side B', 'Lone'], ['Dark Side', 'Somebody']], first: 'The Dark Side of the Moon', kept: ['Wish You Were Here', 'Dark Side'], dropped: ['Side B'] },
		{ typed: 'bjork homogenic', theirs: [['Homogenic Remixes', VA], ['Post', 'Björk'], ['Homogenic', 'Björk']], first: 'Homogenic', kept: ['Post', 'Homogenic Remixes'] },
		{ typed: 'sigur ros agaetis byrjun', theirs: [['Takk...', 'Sigur Rós'], ['Ágætis byrjun', 'Sigur Rós']], first: 'Ágætis byrjun', kept: ['Takk...'] },
		{ typed: 'motorhead ace of spades', theirs: [['Spades', 'X'], ['Ace of Spades', 'Motörhead']], first: 'Ace of Spades', dropped: ['Spades'] },
		{ typed: 'simon & garfunkel bookends', theirs: [['Bridge over Troubled Water', 'Simon & Garfunkel'], ['Bookends', 'Simon & Garfunkel'], ['Ends', 'X']], first: 'Bookends', kept: ['Bridge over Troubled Water'], dropped: ['Ends'] },
		{ typed: 'mo forever neverland', theirs: [['Neverland', 'X'], ['Forever Neverland', 'MØ']], first: 'Forever Neverland', dropped: ['Neverland'] },
		{ typed: 'acdc back in black', theirs: [['Black', 'Pearl Jam'], ['Back in Black', 'AC/DC'], ['Highway to Hell', 'AC/DC']], first: 'Back in Black', kept: ['Highway to Hell'], dropped: ['Black'] },
		{ typed: 'r.e.m. automatic', theirs: [['Automatic', 'The Jesus and Mary Chain'], ['Automatic for the People', 'R.E.M.']], first: 'Automatic for the People', kept: ['Automatic'] },
		{ typed: "guns n' roses appetite", theirs: [['Use Your Illusion I', "Guns N' Roses"], ['Appetite for Destruction', "Guns N' Roses"]], first: 'Appetite for Destruction', kept: ['Use Your Illusion I'] },
		// A song and its artist: the album the song is on stays beside the single.
		{ typed: 'blinding lights the weeknd', theirs: [['After Hours', 'The Weeknd'], ['Lights', 'Ellie Goulding'], ['Blinding Lights', 'The Weeknd'], ['Blinding Lights (Remix)', 'Somebody']], first: 'Blinding Lights', kept: ['After Hours', 'Blinding Lights (Remix)'], dropped: ['Lights'] },
		// The library's copy first among equals, once.
		{ typed: 'frusciante', mine: [['Curtains', 'John Frusciante']], theirs: [['Curtains', 'John Frusciante'], ['The Empyrean', 'John Frusciante']], first: 'Curtains', kept: ['The Empyrean'] },
		{ typed: 'curtains', mine: [['Curtains', 'John Frusciante']], theirs: [['Curtains', 'Tindersticks']], first: 'Curtains', kept: ['Curtains'] },
		// Nothing has every word: nothing goes, and the order is the merge's.
		{ typed: 'xyzzy plugh', theirs: [['Abbey Road', 'The Beatles'], ['Kid A', 'Radiohead']], first: 'Abbey Road', kept: ['Kid A'] },
		{ typed: 'love xyzzy', theirs: [['Abbey Road', 'The Beatles'], ['Love', 'The Cult']], first: 'Love', kept: ['Abbey Road'] },
		{ typed: '', theirs: [['Abbey Road', 'The Beatles'], ['Kid A', 'Radiohead']], first: 'Abbey Road', kept: ['Kid A'] },
		{ typed: 'the the', theirs: [['Infected', 'The The'], ['Soul Mining', 'The The']], first: 'Infected', kept: ['Soul Mining'] }
	];
	const build = (c: Case) => ({
		mine: (c.mine ?? []).map(([title, artist], i) => album('library', `L${i}`, title, artist)),
		theirs: c.theirs.map(([title, artist], i) => album('youtube', `M${i}`, title, artist))
	});
	const r = (typed: string, a: SearchAlbum) => relevance(typedWords(typed), a.title, [a.artist]);

	it('is a set of at least thirty searches', () => {
		expect(cases.length).toBeGreaterThanOrEqual(30);
	});
	for (const c of cases) {
		it(`"${c.typed}"`, () => {
			const { mine, theirs } = build(c);
			const merged = mergeAlbums(mine, theirs);
			const got = rankAlbums(mine, theirs, c.typed);
			const titles = got.map((a) => a.title);
			// Only what the merge has, each once.
			expect(new Set(got).size).toBe(got.length);
			for (const a of got) expect(merged).toContain(a);
			// Best first: by tier, then by words found; alike, in the merge's order (the library's first).
			for (let i = 1; i < got.length; i++) {
				const [p, q] = [r(c.typed, got[i - 1]), r(c.typed, got[i])];
				const order = tierOf(p) - tierOf(q) || p.found - q.found;
				expect(order).toBeGreaterThanOrEqual(0);
				if (order === 0) expect(merged.indexOf(got[i - 1])).toBeLessThan(merged.indexOf(got[i]));
			}
			// The drop rule: only when an album has every word; never such an album; never the library's; never one with half
			// the words or more, or by the artist of an album with every word (Various Artists is nobody).
			const complete = merged.filter((a) => tierOf(r(c.typed, a)) > 0);
			const artists = new Set(complete.map((a) => relevanceWords(a.artist).join(' ')).filter((k) => k !== 'various artists'));
			for (const a of merged) {
				const kept = got.includes(a);
				const m = r(c.typed, a);
				const mustStay = !complete.length || a.sourceId === 'library' || m.found * 2 >= m.wanted || artists.has(relevanceWords(a.artist).join(' '));
				expect(kept, `${a.title} by ${a.artist}`).toBe(mustStay);
			}
			if (c.first !== undefined) expect(titles[0]).toBe(c.first);
			for (const t of c.kept ?? []) expect(titles, `kept: ${t}`).toContain(t);
			for (const t of c.dropped ?? []) expect(titles, `dropped: ${t}`).not.toContain(t);
		});
	}
	it('keeps the library\'s card of an album both have, first among equals', () => {
		const got = rankAlbums([album('library', '1', 'Curtains', 'John Frusciante')], [album('youtube', 'M1', 'Curtains', 'John Frusciante'), album('youtube', 'M2', 'Curtains', 'Tindersticks')], 'curtains');
		expect(got.map((a) => `${a.sourceId}:${a.artist}`)).toEqual(['library:John Frusciante', 'youtube:Tindersticks']);
	});
});

describe('mergeTubeAlbums', () => {
	const yta = (id: string, title: string, artist: string) => album('youtube', id, title, artist);
	it('lists the albums of the search for everything first (the card\'s first), then the filter\'s, each once', () => {
		const found = [yta('C', 'Card Album', 'Various Artists'), yta('R1', 'Row One', 'A')];
		const filtered = [yta('C', 'Card Album', 'Various Artists'), yta('F1', 'Filter One', 'B'), yta('X', 'row one', 'A'), yta('F2', 'Filter Two', 'C')];
		expect(mergeTubeAlbums(found, filtered).map((a) => a.id)).toEqual(['C', 'R1', 'F1', 'F2']);
	});
	it('takes only the filter\'s first ten', () => {
		const filtered = Array.from({ length: 14 }, (_, i) => yta(`F${i}`, `Album ${i}`, 'Somebody'));
		expect(FILTERED_ALBUMS).toBe(10);
		expect(mergeTubeAlbums([], filtered).map((a) => a.id)).toEqual(filtered.slice(0, 10).map((a) => a.id));
		expect(mergeTubeAlbums([yta('R', 'Row', 'A')], filtered, 2).map((a) => a.id)).toEqual(['R', 'F0', 'F1']);
	});
	it('is the search for everything\'s albums when the filter gave none (late, or failed)', () => {
		const found = [yta('C', 'Card Album', 'Various Artists'), yta('R1', 'Row One', 'A')];
		expect(mergeTubeAlbums(found, [])).toEqual(found);
		expect(mergeTubeAlbums([], [])).toEqual([]);
	});
});

describe('the Albums row, for four searches', () => {
	const yta = (id: string, title: string, artist: string) => album('youtube', id, title, artist);
	const row = (typed: string, mine: SearchAlbum[], found: SearchAlbum[], filtered: SearchAlbum[]) => rankAlbums(mine, mergeTubeAlbums(found, filtered), typed).map((a) => `${a.title} · ${a.artist}`);
	it('"love poetry and revolution": the compilation first, then what has most of the words (YouTube\'s real rows, 12-10)', () => {
		const LPR = 'Love, Poetry And Revolution: A Journey Through The British Psychedelic And Underground Scenes 1966 - 1972';
		// The core's albums of the search for everything: the card, then its three album rows (found_album_card_live.json).
		const found = [yta('MPREb_EWFYPI5IQ4q', LPR, 'Various Artists'), yta('MPREb_Ho7Zg4HmNIz', 'Poetry & Music from the South Revolution', 'Los News'), yta('MPREb_DfncBfQFUDR', 'Amplified Revolutionaries', 'Modern Rock Revolution'), yta('MPREb_NNKzipjDRsM', 'About Love Sometimes..the poetry of soul', 'Albert Michael Ward')];
		// The "Albums" filter's first ten (search_albums_live.json).
		const filtered = [
			yta('MPREb_EWFYPI5IQ4q', LPR, 'Various Artists'),
			yta('MPREb_Ho7Zg4HmNIz', 'Poetry & Music from the South Revolution', 'Los News'),
			yta('MPREb_DfncBfQFUDR', 'Amplified Revolutionaries', 'Modern Rock Revolution'),
			yta('MPREb_5SL55hRAkc5', 'Revenge of the 9th Prince', '9th Prince'),
			yta('MPREb_nrSrgdb36ft', 'THE TORTURED POETS DEPARTMENT', 'Taylor Swift'),
			yta('MPREb_NNKzipjDRsM', 'About Love Sometimes..the poetry of soul', 'Albert Michael Ward'),
			yta('MPREb_cvH7HkBox75', 'Gully Boy (Original Motion Picture Soundtrack)', 'Karsh Kale, Dub Sharma, Rishi Rich & DIVINE'),
			yta('MPREb_FFYalLPAlFz', 'Rhythm And Poetry', 'B-Jamin'),
			yta('MPREb_ZKCuY9s47x8', 'Audacity', 'Sir William'),
			yta('MPREb_fXs38KSr6D6', 'Skroof Testament (Sunday School)', 'Rev Tumza')
		];
		expect(row('love poetry and revolution', [], found, filtered)).toEqual([`${LPR} · Various Artists`, 'Poetry & Music from the South Revolution · Los News', 'About Love Sometimes..the poetry of soul · Albert Michael Ward']);
		// The filter late or failed: the card's album still leads (the core lists it), the rest as before.
		expect(row('love poetry and revolution', [], found, [])[0]).toBe(`${LPR} · Various Artists`);
	});
	it('"simon and garfunkel": their albums first ("&" is "and"), then albums with one of the names (half the words)', () => {
		const found = [yta('B', 'Bookends', 'Simon & Garfunkel'), yta('S', 'Simon', 'Somebody Else')];
		const filtered = [yta('B', 'Bookends', 'Simon & Garfunkel'), yta('W', 'Bridge over Troubled Water', 'Simon & Garfunkel'), yta('P', 'Graceland', 'Paul Simon'), yta('G', 'The Graduate (Original Soundtrack)', 'Simon & Garfunkel')];
		expect(row('simon and garfunkel', [], found, filtered)).toEqual(['Bookends · Simon & Garfunkel', 'Bridge over Troubled Water · Simon & Garfunkel', 'The Graduate (Original Soundtrack) · Simon & Garfunkel', 'Simon · Somebody Else', 'Graceland · Paul Simon']);
	});
	it('"kind of blue": the listener\'s copy first, the edition next; a library album with one word stays, an unrelated album goes', () => {
		const mine = [album('library', '7', 'Kind of Blue', 'Miles Davis'), album('library', '9', 'Blue Train', 'John Coltrane')];
		const found = [yta('K', 'Kind of Blue', 'Miles Davis'), yta('L', 'Kind Of Blue (Legacy Edition)', 'Miles Davis')];
		const filtered = [yta('K', 'Kind of Blue', 'Miles Davis'), yta('L', 'Kind Of Blue (Legacy Edition)', 'Miles Davis'), yta('M', 'Sketches of Spain', 'Miles Davis'), yta('R', 'Red', 'Taylor Swift'), yta('J', 'Blue', 'Joni Mitchell')];
		const got = rankAlbums(mine, mergeTubeAlbums(found, filtered), 'kind of blue');
		expect(got.map((a) => `${a.sourceId}:${a.title}`)).toEqual(['library:Kind of Blue', 'youtube:Kind Of Blue (Legacy Edition)', 'library:Blue Train', 'youtube:Blue', 'youtube:Sketches of Spain']);
	});
	it('"blinding lights the weeknd": the single, then the album it is on; a song with "lights" alone goes', () => {
		const found = [yta('S', 'Blinding Lights', 'The Weeknd')];
		const filtered = [yta('A', 'After Hours', 'The Weeknd'), yta('S', 'Blinding Lights', 'The Weeknd'), yta('E', 'Lights', 'Ellie Goulding'), yta('D', 'After Hours (Deluxe)', 'The Weeknd'), yta('X', 'Blinding Lights (Remixes)', 'The Weeknd')];
		expect(row('blinding lights the weeknd', [], found, filtered)).toEqual(['Blinding Lights · The Weeknd', 'Blinding Lights (Remixes) · The Weeknd', 'After Hours · The Weeknd', 'After Hours (Deluxe) · The Weeknd']);
	});
});

describe('rankSongs', () => {
	const tune = (key: string, title: string, artist: string, album?: string): LibraryItem => ({ key, title, artist, ...(album ? { album } : {}), refs: {}, addedAt: 0 }) as LibraryItem;
	it('puts the song the words name first, its title and artist either way round', () => {
		const list = [tune('c', 'Hey Jude', 'A Cover Band'), tune('j', 'Jude', 'X'), tune('b', 'Hey Jude - Remastered 2015', 'The Beatles')];
		expect(rankSongs(list, 'hey jude beatles').map((s) => s.key)).toEqual(['b', 'c', 'j']);
		expect(rankSongs(list, 'beatles hey jude')[0].key).toBe('b');
	});
	it('keeps the order songs came in when they answer alike', () => {
		const list = [tune('1', 'Hey Jude', 'A Cover Band'), tune('2', 'Hey Jude', 'The Beatles'), tune('3', 'Hey Jude', 'Another')];
		expect(rankSongs(list, 'hey jude').map((s) => s.key)).toEqual(['1', '2', '3']);
		expect(rankSongs(list, '').map((s) => s.key)).toEqual(['1', '2', '3']);
	});
	it('counts the album a song is on', () => {
		const list = [tune('l', 'Love', 'The Cult'), tune('t', 'Talking Out of Turn', 'Somebody', 'Love, Poetry And Revolution'), tune('r', 'Revolution', 'The Beatles')];
		expect(rankSongs(list, 'love poetry and revolution').map((s) => s.key)).toEqual(['t', 'l', 'r']);
	});
	it('ranks each source before the merge, which still starts with the library', () => {
		const ranked = [
			{ sourceId: 'library', name: 'Your library', items: [tune('lib-loose', 'Love Song', 'X'), tune('lib-hit', 'Revolution', 'Somebody', 'Love, Poetry And Revolution')] },
			{ sourceId: 'youtube', name: 'YouTube Music', items: [tune('yt-loose', 'Poetry', 'Y'), tune('yt-hit', 'Love, Poetry And Revolution', 'Z')] }
		].map((s) => ({ ...s, items: rankSongs(s.items, 'love poetry and revolution') }));
		expect(mergeSongs(ranked, () => false).map((s) => s.key)).toEqual(['lib-hit', 'yt-hit', 'lib-loose', 'yt-loose']);
	});
});

describe('the card at the top and the artists, read by words', () => {
	it('takes the catalogue\'s artist for "&" typed as "and" (by name alone it did not)', () => {
		const first = yt('UCs', 'Simon & Garfunkel');
		const artists = rankArtists([], [yt('UCp', 'Paul Simon'), yt('UCa', 'Art Garfunkel')], 'simon and garfunkel', first, byWords);
		expect(artists[0].name).toBe('Simon & Garfunkel');
		expect(pickTop('simon and garfunkel', artists, [], { firstArtist: first }, inLibrary, byWords)).toMatchObject({ kind: 'artist', artist: { id: 'UCs' } });
		expect(pickTop('simon and garfunkel', artists, [], { firstArtist: first }, inLibrary)).toEqual({ kind: 'track' });
	});
	it('takes the album the catalogue puts first when the words name its title and artist together', () => {
		const first = album('youtube', 'M', 'The Dark Side of the Moon', 'Pink Floyd');
		expect(pickTop('dark side of the moon pink floyd', [], [], { firstAlbum: first }, inLibrary, byWords)).toMatchObject({ kind: 'album', album: { id: 'M' } });
		expect(pickTop('pink floyd dark side', [], [], { firstAlbum: first }, inLibrary, byWords).kind).toBe('album');
		expect(pickTop('dark side of the moon pink floyd', [], [], { firstAlbum: first }, inLibrary)).toEqual({ kind: 'track' });
		// A compilation's card, typed as the owner typed it.
		const lpr = album('youtube', 'C', 'Love, Poetry And Revolution: A Journey Through The British Psychedelic And Underground Scene 1966 To 1972', 'Various Artists');
		expect(pickTop('love poetry and revolution', [], [], { firstAlbum: lpr }, inLibrary, byWords)).toMatchObject({ kind: 'album', album: { id: 'C' } });
	});
	it('still does not take a card about something else', () => {
		expect(pickTop('under the bridge', [], [], { firstArtist: yt('UCr', 'Red Hot Chili Peppers') }, inLibrary, byWords)).toEqual({ kind: 'track' });
		expect(pickTop('love poetry and revolution', [], [], { firstAlbum: album('youtube', 'X', 'Love', 'The Cult') }, inLibrary, byWords)).toEqual({ kind: 'track' });
	});
	it('reads the existing artist rules the same way', () => {
		const mine = [lib('1', 'Frusciante World', { channel: true }), lib('3', 'John Frusciante'), lib('5', 'Trickfinger, John Frusciante')];
		expect(rankArtists(mine, [yt('UCk', 'Josh Klinghoffer')], 'frusciante', yt('UCj', 'John Frusciante'), byWords).map((a) => a.name)).toEqual(['John Frusciante', 'Josh Klinghoffer']);
		expect(rankArtists([lib('1', 'A One'), lib('2', 'A Two')], [yt('3', 'A Three')], 'zzz', null, byWords).map((a) => a.id)).toEqual(['1', '2', '3']);
	});
});
