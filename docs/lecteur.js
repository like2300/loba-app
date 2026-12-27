// Lecteur vidéo du site : mêmes commandes, mêmes icônes et mêmes touches que l'application (ui/watch.slint).
// Emploi : <div class="lecteur" data-titre="…"><video controls src="…"></video></div>
// data-pistes (facultatif) : [["Nom", "fichier.mp4"], …], une version de la vidéo par son.
// Sans JavaScript, le lecteur du navigateur reste en place.
{
// Tracés copiés de ui/icons.
const traces = {
  play: '<path fill="currentColor" d="M7 4.5v15l12-7.5z"/>',
  pause: '<path stroke-width="4" d="M8 6v12M16 6v12"/>',
  rewind: '<path d="M4 5v5h5"/><path d="M4.6 10A8 8 0 1 1 4 13"/><path stroke-width="1.8" d="M9.5 10.5v5M13.2 10.5h2.2v5h-2.2z"/>',
  forward: '<path d="M20 5v5h-5"/><path d="M19.4 10A8 8 0 1 0 20 13"/><path stroke-width="1.8" d="M8.8 10.5v5M12.5 10.5h2.2v5h-2.2z"/>',
  volume: '<path fill="currentColor" d="M4 9.5v5h3.5L12 18.5v-13L7.5 9.5z"/><path d="M15.5 9a4 4 0 0 1 0 6M18 6.5a8 8 0 0 1 0 11"/>',
  mute: '<path fill="currentColor" d="M4 9.5v5h3.5L12 18.5v-13L7.5 9.5z"/><path d="M16 9.5l5 5M21 9.5l-5 5"/>',
  captions: '<rect x="3" y="5" width="18" height="14" rx="2.5"/><path d="M6.5 12h5M14 12h3.5M6.5 15.5h2.5M11.5 15.5h6"/>',
  light: '<circle cx="12" cy="12" r="4"/><path d="M12 3v2M12 19v2M3 12h2M19 12h2M5.6 5.6l1.4 1.4M17 17l1.4 1.4M5.6 18.4L7 17M17 7l1.4-1.4"/>',
  fullscreen: '<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>',
  window: '<path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5"/>',
  mini: '<path d="M20 11V7a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h4"/><rect fill="currentColor" x="13" y="14" width="7.5" height="5.5" rx="1"/>',
  check: '<path d="M5 12.5l4.5 4.5L19 7.5"/>',
};
const icone = n => `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${traces[n]}</svg>`;
const bouton = (action, dessin, nom) => `<button type="button" class="l-b" data-a="${action}" aria-label="${nom}" data-nom="${nom}">${icone(dessin)}</button>`;
const horloge = t => {
  t = Math.floor(t || 0);
  const h = Math.floor(t / 3600), m = Math.floor(t / 60) % 60, s = String(t % 60).padStart(2, '0');
  return h ? `${h}:${String(m).padStart(2, '0')}:${s}` : `${m}:${s}`;
};
const doigt = matchMedia('(pointer:coarse)');
const visibles = new Set(); // Films en lecture et à l'écran.

document.querySelectorAll('.lecteur').forEach(boite => {
  const video = boite.querySelector('video'), $ = s => boite.querySelector(s), $$ = s => [...boite.querySelectorAll(s)];
  const pistes = JSON.parse(boite.dataset.pistes || '[]');
  const texte = video.textTracks[0], textes = texte ? ['Aucun', video.querySelector('track').label] : [];
  const choix = pistes.length > 1 || texte;
  let piste = 0, sousTitres = video.querySelector('track[default]') ? 1 : 0, fort = 1, attente, enGlisse = false;

  video.controls = false;
  video.removeAttribute('tabindex');
  boite.classList.add('pret', 'veille');
  boite.tabIndex = 0;
  boite.setAttribute('role', 'group');
  boite.setAttribute('aria-label', `Lecteur vidéo : ${boite.dataset.titre}`);
  boite.insertAdjacentHTML('afterbegin', '<canvas class="l-lueur" width="32" height="18" aria-hidden="true"></canvas>');
  boite.insertAdjacentHTML('beforeend', `
    <p class="l-texte"></p>
    <div class="l-haut"><b></b>${bouton('mini', 'mini', 'Réduire')}</div>
    <div class="l-centre">${bouton('recule', 'rewind', '-10 s')}${bouton('lecture', 'play', 'Lecture')}${bouton('avance', 'forward', '+10 s')}</div>
    <div class="l-barre">
      <input class="l-glisse l-temps" type="range" min="0" max="1" step="0.1" value="0" aria-label="Position">
      <div class="l-rang">
        <span class="l-large">${bouton('lecture', 'play', 'Lecture')}${bouton('recule', 'rewind', '-10 s')}${bouton('avance', 'forward', '+10 s')}${bouton('son', 'volume', 'Son')}<input class="l-glisse l-volume" type="range" min="0" max="1" step="0.05" value="1" aria-label="Volume"></span>
        <span class="l-heure"></span>
        ${choix ? bouton('langues', 'captions', 'Langues') : ''}${bouton('ambiance', 'light', 'Ambiance')}${bouton('ecran', 'fullscreen', 'Écran')}
      </div>
    </div>
    <div class="l-menu" hidden></div>`);
  $('.l-haut b').textContent = boite.dataset.titre;

  // Les commandes disparaissent après 2,5 s de lecture, comme dans l'application.
  const menu = $('.l-menu'), temps = $('.l-temps'), volume = $('.l-volume');
  const eveille = () => {
    boite.classList.add('veille');
    clearTimeout(attente);
    attente = setTimeout(() => {
      const survol = !doigt.matches && $('.l-barre').matches(':hover');
      if (video.paused || enGlisse || survol || !menu.hidden || boite.querySelector('.l-b:focus-visible,.l-glisse:focus-visible')) return eveille();
      boite.classList.remove('veille');
    }, 2500);
  };

  const dessine = (b, n, nom) => { b.innerHTML = icone(n); b.dataset.nom = nom; b.setAttribute('aria-label', nom); };
  const remplit = g => g.style.setProperty('--p', `${100 * g.value / (g.max || 1)}%`);
  const montreTemps = () => {
    const d = video.duration || 0;
    temps.max = d || 1;
    if (!enGlisse) temps.value = video.currentTime;
    temps.setAttribute('aria-valuetext', `${horloge(temps.value)} sur ${horloge(d)}`);
    remplit(temps);
    $('.l-heure').textContent = `${horloge(temps.value)} / ${horloge(d)}`;
  };
  const montreEtat = () => $$('[data-a=lecture]').forEach(b => dessine(b, video.paused ? 'play' : 'pause', video.paused ? 'Lecture' : 'Pause'));
  const montreSon = () => {
    const v = video.muted ? 0 : video.volume;
    volume.value = v;
    remplit(volume);
    dessine($('[data-a=son]'), v > 0 ? 'volume' : 'mute', 'Son');
  };
  const montreTexte = () => {
    $('.l-texte').textContent = sousTitres && texte.activeCues ? [...texte.activeCues].map(c => c.text.replace(/<[^>]+>/g, '')).join('\n') : '';
  };

  // Ambiance : la lumière du film déborde autour de l'image.
  const toile = $('.l-lueur'), pinceau = toile.getContext('2d');
  const eclaire = source => { try { pinceau.drawImage(source, 0, 0, 32, 18); } catch { /* image pas encore prête */ } };
  let ambiance = true, dernier = 0;
  const suitFilm = t => {
    if (video.paused) return;
    if (ambiance && t - dernier > 120) { dernier = t; eclaire(video); }
    requestAnimationFrame(suitFilm);
  };
  if (video.poster) {
    const affiche = new Image();
    affiche.onload = () => { if (video.paused && !video.currentTime) eclaire(affiche); };
    affiche.src = video.poster;
  }

  const lecture = () => video.paused ? video.play().catch(() => {}) : video.pause();
  const saute = s => { video.currentTime = Math.min(Math.max(video.currentTime + s, 0), video.duration || 0); };
  const regle = v => { video.muted = false; video.volume = Math.min(Math.max(v, 0), 1); };
  const son = () => {
    if (!video.muted && video.volume > 0) { fort = video.volume; regle(0); } else regle(Math.max(fort, .2));
  };
  const plein = () => document.fullscreenElement === boite;
  const ecran = () => {
    if (plein()) document.exitFullscreen();
    else if (boite.requestFullscreen) boite.requestFullscreen().catch(() => {});
    else video.webkitEnterFullscreen?.(); // iPhone : seule la vidéo passe en plein écran.
  };
  const mini = () => {
    if (document.pictureInPictureElement === video) document.exitPictureInPicture();
    else video.requestPictureInPicture?.().catch(() => {});
  };
  // On change de son sans perdre l'instant de la scène.
  const prendPiste = i => {
    if (i === piste) return;
    const t = video.currentTime;
    piste = i;
    video.src = pistes[i][1];
    video.addEventListener('loadedmetadata', () => { video.currentTime = t; video.play().catch(() => {}); }, { once: true });
    montreChoix();
  };
  const dehors = [...boite.parentNode.querySelectorAll('[data-piste]')];
  dehors.forEach(b => b.addEventListener('click', () => prendPiste(+b.dataset.piste)));
  const montreChoix = () => {
    dehors.forEach(b => b.setAttribute('aria-pressed', +b.dataset.piste === piste));
    const liste = (titre, noms, ici, genre) => noms.length ? `<div role="radiogroup" aria-label="${titre}"><p>${titre}</p>${noms.map((n, i) =>
      `<button type="button" role="radio" aria-checked="${i === ici}" data-${genre}="${i}">${icone('check')}<span>${n}</span></button>`).join('')}</div>` : '';
    menu.innerHTML = liste('Audio', pistes.map(p => p[0]), piste, 'audio') + liste('Sous-titres', textes, sousTitres, 'texte');
  };
  const ouvreMenu = oui => {
    menu.hidden = !oui;
    $('[data-a=langues]')?.classList.toggle('actif', oui);
    $('[data-a=langues]')?.setAttribute('aria-expanded', oui);
  };
  menu.addEventListener('click', e => {
    const b = e.target.closest('button');
    if (!b) return;
    const genre = b.dataset.audio ? 'audio' : 'texte', i = +b.dataset[genre];
    if (genre === 'audio') prendPiste(i); else { sousTitres = i; montreTexte(); montreChoix(); }
    $(`[data-${genre}="${i}"]`).focus();
  });

  const actions = {
    lecture, son, ecran, mini,
    recule: () => saute(-10),
    avance: () => saute(10),
    langues: () => ouvreMenu(menu.hidden),
    ambiance: () => {
      ambiance = !ambiance;
      boite.classList.toggle('sombre', !ambiance);
      $('[data-a=ambiance]').classList.toggle('actif', ambiance);
      $('[data-a=ambiance]').setAttribute('aria-pressed', ambiance);
      if (ambiance && video.currentTime) eclaire(video);
    },
  };
  boite.addEventListener('click', e => {
    const b = e.target.closest('[data-a]');
    if (b) { eveille(); actions[b.dataset.a](); }
  });

  // Sur l'image : un clic lance ou arrête, un appui du doigt montre ou cache les commandes.
  let toucher = false;
  video.addEventListener('pointerdown', e => { toucher = e.pointerType === 'touch'; });
  video.addEventListener('click', () => {
    if (!menu.hidden) return ouvreMenu(false);
    if (!toucher) return lecture();
    if (boite.classList.contains('veille') && !video.paused) boite.classList.remove('veille'); else eveille();
  });
  video.addEventListener('dblclick', e => {
    if (!toucher) return ecran();
    const x = e.offsetX / video.clientWidth;
    if (x < 1 / 3) saute(-10); else if (x > 2 / 3) saute(10);
  });
  boite.addEventListener('pointermove', e => { if (e.pointerType !== 'touch') eveille(); });
  boite.addEventListener('focusin', eveille);

  boite.addEventListener('keydown', e => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const surBouton = e.target.closest('button'), surGlisse = e.target.closest('input');
    const touches = {
      k: lecture, m: son, f: ecran, i: mini,
      ' ': surBouton ? null : lecture,
      ArrowLeft: surGlisse === volume ? null : () => saute(-10),
      ArrowRight: surGlisse === volume ? null : () => saute(10),
      ArrowUp: () => regle(video.volume + .1),
      ArrowDown: () => regle(video.volume - .1),
      Escape: menu.hidden ? null : () => { ouvreMenu(false); $('[data-a=langues]').focus(); },
    };
    eveille();
    const fait = touches[e.key.length === 1 ? e.key.toLowerCase() : e.key];
    if (fait) { e.preventDefault(); fait(); }
  });

  temps.addEventListener('input', () => { enGlisse = true; montreTemps(); });
  temps.addEventListener('change', () => { enGlisse = false; video.currentTime = +temps.value; });
  volume.addEventListener('input', () => regle(+volume.value));

  // Un seul film parle à la fois.
  video.addEventListener('play', () => document.querySelectorAll('.lecteur video').forEach(v => { if (v !== video) v.pause(); }));
  video.addEventListener('play', () => { montreEtat(); eveille(); requestAnimationFrame(suitFilm); });
  video.addEventListener('pause', () => { montreEtat(); eveille(); });
  video.addEventListener('seeked', () => { if (ambiance) eclaire(video); });
  video.addEventListener('volumechange', montreSon);
  ['timeupdate', 'loadedmetadata', 'durationchange', 'seeking'].forEach(n => video.addEventListener(n, montreTemps));
  document.addEventListener('fullscreenchange', () => {
    boite.classList.toggle('plein', plein());
    dessine($('[data-a=ecran]'), plein() ? 'window' : 'fullscreen', 'Écran');
  });
  if (texte) {
    texte.mode = 'hidden'; // Le navigateur lit le fichier, Loba dessine le texte.
    texte.addEventListener('cuechange', montreTexte);
    // iPhone montre ses propres sous-titres en plein écran.
    video.addEventListener('webkitbeginfullscreen', () => { if (sousTitres) texte.mode = 'showing'; });
    video.addEventListener('webkitendfullscreen', () => { texte.mode = 'hidden'; });
  }
  // Le menu flottant de la page se cache pendant le film.
  let visible = false;
  const laisse = () => {
    visibles[visible && !video.paused ? 'add' : 'delete'](video);
    document.body.classList.toggle('film-joue', visibles.size > 0);
  };
  new IntersectionObserver(([x]) => { visible = x.isIntersecting; laisse(); }, { threshold: .5 }).observe(boite);
  video.addEventListener('play', laisse);
  video.addEventListener('pause', laisse);
  if (!document.pictureInPictureEnabled) $('[data-a=mini]').remove();
  $('[data-a=ambiance]').classList.add('actif');
  $('[data-a=ambiance]').setAttribute('aria-pressed', true);
  montreChoix(); montreEtat(); montreSon(); montreTemps();
});
}
