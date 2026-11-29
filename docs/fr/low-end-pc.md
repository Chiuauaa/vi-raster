# Cible PC modeste (branche `pascal-hdd-i3`)

Objectif : la version Xbox Series 1.0.2.1 de GTA VI dans le monde à environ 25 i/s, en rastérisation (sans lancer
de rayons), sur

| Pièce | Machine | Ce que cela veut dire ici |
| --- | --- | --- |
| Processeur | Core i3-8100 : 4 cœurs, 4 threads, 3,6 GHz, sans turbo | la console a 8 cœurs Zen 2 / 16 threads (environ 7 pour le titre) ; pas de `clzero`, `clwb`, `rdpid`, `rdpru`, SSE4a, SHA |
| Carte graphique | GeForce GTX 1070 8 Go (Pascal) | pas de mesh shaders (D3D12 tier none, pas de `VK_EXT_mesh_shader`), vagues de 32 voies |
| Mémoire | 16 Go | la couche et le titre prennent 20 à 25 Go sur les machines mesurées |
| Stockage | disques durs 5 400-7 200 tr/min (btrfs) ; le seul SSD porte les systèmes | la console lit en NVMe à 2,4 Go/s |
| Système | CachyOS (Linux) et Windows 11 sur le SSD (13 Go libres) | sous Linux, VIctory passe par Proton/vkd3d-proton |

Attente honnête : le travail processeur du titre seul a été mesuré à 30 i/s stables sans rien dessiner sur un
processeur de bureau à 8 cœurs. Sur 4 threads sans SMT, ce travail seul tombe probablement sous 25 i/s dans le
monde, avant les threads de la couche. Tout ce qui suit réduit la part de la couche ; la mesure du premier jour dira
si le titre tient.

## Fait sur cette branche

| Changement | Où | Preuve |
| --- | --- | --- |
| Mode disque pour DirectStorage : démarrage dans l'ordre du disque (C-SCAN) sur 1 024 lectures en attente par file, au plus 2 lectures de fichier à la fois, décompression zlib/BCPack sur tous les workers ; `VICTORY_DSTORAGE_HDD=1` ou détection Windows de la pénalité de recherche | `third_party/victory/crates/victory-hle/src/modules/dstorage.rs` | 7 tests unitaires ; modèle Python sur le disque 5 400 tr/min de cette machine : 10,1 → 20,2 Mo/s en lectures aléatoires de 48 à 512 Kio (mesuré) |
| Pools de workers 3/2/2 sous 8 processeurs logiques (au lieu de 8/6/4) ; les workers de pipelines restent à 3 (avec 1, le monde est resté noir de longues minutes sur un i3-8100 : environ 2 100 à 2 450 dessins par image écartés « being made ») | `crates/anyxboxx/src/run/settings.rs` | tests unitaires ; workers de pipelines observés en jeu (journal VIctory), pools non mesurés |
| `anyxboxx run --console series-s` transmis à `victory run` | `crates/anyxboxx/src/run/` | test unitaire |
| Profil `linux-nvidia` (CLI `--profile linux-nvidia` et le lanceur) : les valeurs Proton de linux-amd pour une carte de 8 Go et `DXVK_CONFIG=dxgi.hideNvidiaGpu = False` ; profils et surcharges acceptent les noms `DXVK_` | `crates/anyxboxx/src/run/settings.rs`, `crates/anyxboxx-launcher/profiles.toml` | tests unitaires ; pas mesuré dans le jeu |
| Formes immédiates `extrq`/`insertq` SSE4a et `rdpid r8..r15` remplacées à leur première faute par un saut vers un stub qui fait la même chose avec des instructions Intel (`VICTORY_PATCH_SSE4A=0`, `VICTORY_PATCH_RDPID=0` pour émuler à chaque fois) | `third_party/victory/crates/victory-loader/src/console_stubs.rs` | stubs exécutés sur le processeur contre la référence sur 6 000 champs aléatoires chacun, tous les registres et drapeaux vérifiés ; un test du patch à la première faute |
| `rdpru` remplacé par `rdtsc; nop` à sa première faute (`VICTORY_PATCH_RDPRU=0` pour émuler à chaque fois) | `third_party/victory/crates/victory-loader/src/console_insn.rs` | test qui exécute le code patché |
| Décodeur des instructions console réécrit d'après les encodages Intel et AMD (copie GPL-2.0 de XCL retirée) ; corrige une boucle `clzero` reconnue sur un `cmp` sans rax, et les boucles derrière un préfixe de segment | `third_party/victory/crates/victory-loader/src/console_decode.rs` | 10 tests unitaires ; mêmes réponses que l'ancien décodeur sur 3 millions d'entrées générées, hors ces deux corrections |
| Mémoire du titre sans copie sous Wine/vkd3d-proton, sur demande : les vues du pool de pages ouvertes en place à travers une vue à nous (`VICTORY_INPLACE_VIEWS=1`, avec `VICTORY_INPLACE=1` ou `2`) ; actif dans `linux-nvidia` depuis le 2026-11-29 (niveau 1 + vues + couture) | `third_party/victory/crates/victory-gpu/src/inplace/wine.rs`, `inplace.rs` ; `LINUX_NVIDIA_ZERO_COPY` dans `crates/anyxboxx/src/run/settings.rs` | tests unitaires (verdict, lignes de découpe) et tests WARP (écrits, pas encore compilés) ; pas mesuré dans le jeu |
| Repris de [M1LK](https://github.com/3cvil/M1LK) : le retour de la mémoire write-combining sauté (`VICTORY_SKIP_WC_BACK=1`), le watchdog du titre désarmé (`VICTORY_NO_WATCHDOG=1`), les deux dans le seul profil `linux-nvidia` ; les rectangles d'effacement envoyés par lots de 16 (tout GPU, même résultat) | `third_party/victory/crates/victory-gpu/src/wc_back.rs`, `host.rs`, `list.rs` ; `victory-hle/src/modules/xmem.rs` ; `victory-loader/src/watchdog.rs` ; `apps/victory/src/run.rs` | tests unitaires (écrits, pas encore compilés) ; mesuré par M1LK sous Windows (plus bas), pas sous Linux |
| Repris de [VIctory-Tux](https://github.com/itzwayago/VIctory-Tux) : les crochets de copie de Wine du portage 2 du rendu (`VICTORY_PORT_DESCRIPTORS=1`), le décalage d'emplacement (`VICTORY_SLOT_BIAS=1`), les tables aux seuls emplacements lus (`VICTORY_TABLE_NAMED_ONLY=1`), `VICTORY_HEAP_ROUND`, les relectures de textures asynchrones (`VICTORY_TEXBACK_ASYNC=1`), le retrait sélectif de niveaux (`VICTORY_TEXTURE_MIP_DROP=1`), `VICTORY_SKIP_WC_BACK=2`, les nombres mesh dynamiques aussi dans le repli mesh (`VICTORY_MESH_DYN_COUNTS=1`), `VICTORY_SKIP_RT=1` ; tous désactivés par défaut, les trois premiers avec `VICTORY_WAIT_RESIDENT=0` et les tampons sur la carte dès 256 Kio dans `linux-nvidia` | `third_party/victory/crates/victory-gpu/src/port_descriptors.rs`, `texback.rs`, `resource.rs`, `wc_back.rs`, `shadow.rs`, `pipeline/make.rs` ; `victory-hle/src/modules/kernel.rs` ; `victory-shader/src/emit/lower.rs`, `shader.rs`, `mod.rs` ; `victory-gpu/src/descriptor/host.rs`, `draw.rs`, `pipeline.rs` | tests unitaires et un test WARP/GPU (écrits, pas encore compilés) ; mesuré par VIctory-Tux sur une RTX 2060 SUPER sous Proton (plus bas), pas ici |

## Réglages à essayer le premier jour (Windows d'abord)

Windows évite les coûts de Wine sur les exceptions, la surveillance d'écriture et le wineserver : sous Linux, la
RX 9070 XT mesurée faisait 3,7 i/s là où les machines Windows de même classe dépassent 20. Les disques durs sont en
btrfs : Windows a besoin de [WinBtrfs](https://github.com/maharmstone/btrfs) ou d'une partition NTFS pour lire le
paquet.

```powershell
anyxboxx run --game-dir <votre paquet> --console series-s `
  --override VICTORY_DSTORAGE_HDD=1 `
  --override VICTORY_PORT_CONSTANTS=1
```

- `--console series-s` : le chemin Series S du titre (cibles de rendu plus petites, 7 776 Mio de mémoire titre au
  lieu de 13,5 Gio).
- La sortie Series S est imposée à 1920x1080 pour correspondre aux tables FidelityFX incluses ; le titre rend en
  interne à 1280x720, puis agrandit l'image. Une sortie 1280x720 ou 4K provoque une erreur de configuration et une
  division par zéro dans l'upscaler. `anyxboxx run` remplace ces valeurs si un profil ou l'environnement en fournit.
- `VICTORY_PORT_CONSTANTS=1` : le tas de constantes de 185 Mo du titre ouvert en place (plus d'envoi de 17 Mo par
  image, plus des ~6 000 remplissages de constantes par image côté processeur). Désactivé par défaut en amont :
  vérifier le journal et l'image.
- Les dessins par mesh shader (dont la végétation) passent par le repli mesh sur Pascal (`VICTORY_MESH_FALLBACK`,
  actif par défaut quand l'hôte n'a pas de mesh shaders ; `0` les abandonne comme avant, comptés dans `DROPPED`).
  Chaque programme mesh tourne aussi comme compute shader qui écrit ses sommets et primitives dans un tampon par
  liste, dessiné par un vertex shader de passage avec le pixel shader et l'état du titre. Les exécutions mesh
  indirectes lisent leurs nombres de groupes sur le GPU : une petite passe change les enregistrements bornés en un
  dispatch indirect (le plus grand nombre) et un dessin indirect par enregistrement. Le tampon est plafonné par
  `VICTORY_MESH_FALLBACK_MB` (64 Mio par défaut, par liste de commandes) : les groupes d'un dispatch au-delà de ce
  qui tient sont coupés, et une exécution indirecte prend toujours un tampon de la taille du plafond. Testé sur la
  GTX 1070 avec des programmes de test seulement, pas encore dans le jeu. `DispatchMeshX` avec arguments indirects
  reste abandonné, comme sur les cartes à mesh shaders.

## La GTX 1070 sous vkd3d-proton (mesuré)

vkd3d-proton 3.2 (Proton Experimental), NVIDIA 580.196.7, une sonde à nous : shader model 6.6, resource binding
tier 3, opérations de vague à 32 voies, atomiques 64 bits sur ressources typées et du tas de descripteurs,
`OpenExistingHeapFromAddress` (il a ouvert 1 Mio de notre mémoire), DXR tier 1.0 (trop lent sur Pascal) ; pas de
mesh shaders, pas d'opérations 16 bits natives (le traducteur n'en demande jamais). Par défaut, le `dxgi.dll` de
DXVK présente la carte comme une AMD (vendor 0x1002, device 0x73df) : le profil `linux-nvidia` l'en empêche.

Les tests de shaders de VIctory sur la carte (`victory-shader` lib, Wine, `--test-threads=1`) : 315 réussis,
1 échoué : `stub_pipeline_is_created` attend que le runtime refuse un conteneur DXIL au condensé faux, ce que
vkd3d-proton ne vérifie pas. Les tests mesh sont sautés (pas de mesh shaders).

### Coordonnées barycentriques sur Pascal (pipelines refusés, mesuré ; remplaçants écrits, pas mesurés en jeu)

La GTX 1070 n'a pas `VK_KHR_fragment_shader_barycentric` : vkd3d-proton annonce `BarycentricsSupported = FALSE` et
refuse avec `E_INVALIDARG` tout pipeline dont le pixel shader déclare `SV_Barycentrics` ou appelle
`GetAttributeAtVertex` (`device.c`, « Attempting to use barycentrics » : son émulation ne vise que l'AMD RDNA1). Dans
la partie du 2026-11-27 19:00 UTC, cela faisait 270 refus de dessins du repli mesh (234 paires de shaders
distinctes, lu dans le journal), plus 20 pipelines vertex/pixel ordinaires. Leurs dessins étaient perdus.

L'hôte le dit maintenant au traducteur (`set_host_barycentrics`, d'après les options 3 de D3D12). Sans
barycentriques, un pixel shader lit des entrées ordinaires à la place : `VICTORYBARY` (trois flottants, même mode
d'interpolation) pour les poids, et des copies constantes `VICTORYVTXB`/`VICTORYVTXC` pour les sommets 1 et 2 d'un
attribut (le sommet 0 est le sommet provoquant, l'élément constant lui-même). Le vertex shader du repli dessine une
liste de triangles sans indices, donc chaque coin connaît sa primitive : il écrit 1 à son coin et 0 aux autres
(interpolés, ce sont les poids) et lit les sommets 1 et 2 dans l'enregistrement de la primitive. Exact, pas une
approximation. Tests : ceux de la traduction et deux dessins par le repli sur la carte (les poids font 1 et varient ;
la copie porte l'attribut). Les pipelines vertex/pixel ordinaires (dessins indexés) restent refusés : un coin y est
partagé par plusieurs triangles. La clé de traduction change, donc la première partie retraduit les shaders.

Première partie avec eux (2026-11-27 21:25 UTC, mesuré) : 282 pipelines de dessin du repli faits, 3 encore refusés
(les trois mêmes pixel shaders qu'avant), puis après 3 min le processus est mort dans le pilote
(`vkCreateGraphicsPipelines Exception 0xc0000005 in Unix call`) en faisant un pipeline refusé auparavant (l'un des
deux en cours). Trouvé grâce à la trace (partie de 21:43 UTC, mesuré) : `[mesh 41b1fbed3ee9b8ff, pixel
b36c288fccc767b0]`. Cause : un registre qui porte deux éléments (xyz et w, par exemple) recevait deux copies de même
nom et même index (le registre seul), donc vkd3d-proton reliait une copie à la sortie de l'autre (« Input signature
element VICTORYVTXC4 (reg 27, mask 0x8) not compatible with VICTORYVTXC4 (reg 18, mask 0x7) ») : il refusait trois
de ces pipelines (les trois qui restaient) et le pilote mourait en faisant le quatrième. L'index d'une copie vaut
maintenant registre x 4 + première colonne ; version 3 du traducteur, donc les traductions en cache sont refaites.
Pas les registres d'entrée : une paire synthétique du repli qui utilise les 32 rangées, avec et sans les
remplaçants, est faite sur la carte. `VICTORY_PIPELINE_TRACE=1` écrit chaque
pipeline graphique avant et après sa création : celui où meurt le pilote est le dernier sans son « made » ;
`VICTORY_BARY_STANDINS=0` coupe les remplaçants (refusés comme avant).

## La mémoire à 16 Go (lu dans le code, pas mesuré)

- Le mode « hôte limité » de VIctory est déjà actif sur tout PC de 32 Go ou moins (`residency::limited_host_ram`) :
  les 20-25 Go mesurés l'étaient avec lui.
- La mémoire du titre est engagée au mappage et résidente au premier accès (`xmem.rs`) ; le modèle de console ne la
  plafonne pas (`--console series-s` ne change que ce que le titre demande). Il faut un grand fichier d'échange.
- Les plus grosses parts de la couche : copies hôte des tampons du titre (aucun plafond côté processeur ;
  `VICTORY_PORT_CONSTANTS=1` retire la copie du tas de constantes de 185 Mo), fenêtres de mémoire du titre (3,3 à
  3,6 Go dans les runs cités ; plafonnées seulement par `VICTORY_WINDOW_BUDGET_MB`, non défini par défaut, et
  seulement sous pression mémoire), instantanés (pool borné à 512 Mio), staging des textures (2,1 Go en fin d'un
  ancien run), la bibliothèque de pipelines mappée (1,3 à 1,5 Go, adossée au fichier, libérée au repos).
- Sur une carte de 8 Go, le débordement de VRAM part en mémoire système (6 Go de mémoire partagée vus sur une
  RTX 5060 8 Go) : le profil `linux-nvidia` reprend les valeurs 8 Go mesurées du lanceur
  (`VICTORY_CARD_BUFFERS_MB=512`, `VICTORY_TEXTURE_ROOM_PERCENT=85`).
- À essayer le premier jour (non mesuré) : `VICTORY_WINDOW_BUDGET_MB=1536`, `VICTORY_SNAPSHOT_POOL=64`,
  `VICTORY_DSTORAGE_STAGING_MB=128`. `VICTORY_LIST_POOL_MB`, `VICTORY_STAGING_POOL_MB`, `VICTORY_VRAM_IDLE_MS` et
  `VICTORY_TEXTURE_MAX_SIZE`, cités par d'anciens docs et préréglages, ne sont pas lus par ce code.

## Mémoire du titre sans copie sous Linux (écrit, pas mesuré)

VIctory garde une copie hôte (un « miroir ») de chaque tampon du titre et de chaque fenêtre de mémoire du titre
qu'un shader utilise, cherche ce que le titre y a écrit, l'envoie et rapatrie ce que les shaders ont écrit : du
travail processeur sur les 4 cœurs et de la RAM à côté de la mémoire du titre (environ 22 Go privés sur les essais
Windows, mémoire du titre et miroirs). En place, le GPU lit et écrit directement les octets du titre.

Pourquoi `VICTORY_INPLACE=1` n'a placé qu'une fenêtre de 2 Mo sous Windows : il ne prend que la mémoire privée
(celle de `XMemVirtualAlloc`, engagée en entier). La mémoire de vues, le pool de pages où le titre projette ses pages
physiques, était refusée : Windows refuse comme tas sa section `SEC_RESERVE`, et un tas ouvert sur la vue du titre
l'empêcherait d'y projeter d'autres pages (erreur 87).

Ce qui change sous Wine et vkd3d-proton (lu dans le source de vkd3d-proton, `libs/vkd3d/device.c` et `memory.c` ;
pas mesuré dans le jeu) :

- `xmem` crée la section du pool de pages en `SEC_COMMIT` sous Wine (un fichier creux, gratuit tant qu'il n'est
  pas touché).
- `OpenExistingHeapFromAddress1` ne vérifie rien de l'adresse : il importe `[adresse, adresse + taille)` par
  `VK_EXT_external_memory_host` (le pilote de la GTX 1070 annonce 4 Kio pour `minImportedHostPointerAlignment`).
  `OpenExistingHeapFromAddress` garde la règle de Windows (la base d'une allocation entière, une seule
  protection) ; `OpenExistingHeapFromFileMapping` projette toute la section, l'importe puis la retire : jamais
  utilisé ici.
- Quand l'import échoue, vkd3d-proton n'échoue pas : il rend un tas de sa propre mémoire, et le GPU travaille
  alors sur d'autres octets que ceux du titre. Rien dans le résultat de l'appel ne le montre.
- Wine ignore tout de l'import : `VirtualFree`/`VirtualProtect` n'échouent jamais avec l'erreur 87. Si le titre
  mettait une autre page dans sa vue, le GPU garderait l'ancienne, sans que rien ne le voie.

Ce que fait `VICTORY_INPLACE_VIEWS=1` (sous Wine seulement ; ignoré avec un avertissement ailleurs) :

- Chaque section reçoit une vue à nous de toute la section (déjà faite pour le code d'atterrissage,
  `inplace::beside`), et des tronçons de cette vue alignés sur 4 Mio autour de ce qui est demandé sont ouverts
  comme tas (des régions). Une région désigne des pages de la section, pas des adresses du titre : elle reste
  juste quoi que le titre projette où. Jamais les vues du titre lui-même.
- Un tampon ou une fenêtre du titre dont les pages de 64 Kio forment une seule suite d'une section (des vues qui
  se suivent en mémoire et dans la section) devient un tampon placé dans une région : rien n'est copié, suivi,
  envoyé ni rapatrié pour lui. Les pages éparses restent des copies.
- Quand le titre projette ou retire des pages à une telle adresse, ce qui y est placé est lâché avant le
  changement (`title_memory_freeing`, comme tout ce qui est en place) ; l'usage suivant le replace ou fait une copie.
- Avant la première région, un auto-test sur une mémoire à lui (une section engagée, deux vues, une partie de
  l'une ouverte) vérifie que le GPU lit ce que le processeur a écrit par l'autre vue et que ses écritures y
  apparaissent ; sinon le réglage ne fait rien pour la partie. Chaque nouvelle région est ensuite lue une fois par
  le GPU (64 Kio) et comparée à ce que lit le processeur ; une majorité d'octets différents coupe le réglage pour
  le reste de la partie.
- `VICTORY_INPLACE_VIEWS_MB` (2048) : le total maximal des régions. Une région est gardée jusqu'à ce que sa section
  disparaisse (rien ne dit quand son dernier tampon lâche le tas), et notre vue d'une section qui a eu des régions
  reste projetée après sa disparition.
- `VICTORY_INPLACE_PROBE=1` lance aussi l'auto-test au démarrage et le journalise.

Pour l'essayer avec le profil `linux-nvidia` (le profil ne l'applique pas ; l'ensemble est
`LINUX_NVIDIA_ZERO_COPY` dans `crates/anyxboxx/src/run/settings.rs`) :

```sh
anyxboxx run --profile linux-nvidia --game-dir <votre paquet> \
  --override VICTORY_INPLACE=2 --override VICTORY_INPLACE_VIEWS=1 --override VICTORY_INPLACE_PROBE=1
```

`VICTORY_INPLACE=1` se limite aux fenêtres hors tampons ; `2` y ajoute les tampons du titre (pas les gros, gardés
dans la mémoire de la carte) et ne rencontre pas l'attente tardive : le profil pose `VICTORY_LATE_WAIT=2` (plus
bas), donc victory-gpu prend `VICTORY_INPLACE=2` comme `1` (fenêtres seulement) et le signale, sauf si
`VICTORY_INPLACE_LATE_OK=1` demande les deux (une expérience : les vols ne connaissent les écritures des shaders que
par les plages que les copies déclarent, et un tampon du titre en place n'a pas de copie ; une lecture de notre part
pourrait y voir des octets qu'une soumission encore en l'air n'a pas écrits, sans compteur pour le montrer).

### Attente tardive étape 2 (`VICTORY_LATE_WAIT=2`, dans `linux-nvidia`)

Les soumissions partent vers la carte sans attente pour chacune ; les octets du titre sont fusionnés sous les
écritures des shaders des vols au lieu de les régler (victory-gpu `host.rs`, `late` et `late_exact`). Mesuré sur la
GTX 1070 / i3-8100, runs Z (`0`) et L2 (`2`), 2026-11-28, tous deux avec le jeu mémoire (`WINDOW_KB=64`,
`WINDOW_TAILS=1`, `TEXTURE_POOL=0`), `MESH_SHARED=1`, `INPLACE=2` + vues, le build de diagnostic ; images de
2 000 à 3 300 dessins :

| | Z (`0`) | L2 (`2`) |
| --- | --- | --- |
| fps (médiane) | 2,6 | 4,3 |
| CPU ms par image (échantillonneur `/proc`) | 828 | 374 |
| carte occupée / à l'arrêt entre soumissions, ms par image (`CARD_SPANS`) | ~186 / ~200 | 166 / 67 |
| CPU du processus (400 % = 4 cœurs) | 221 % | 158 % |

Aucun nouveau type d'avertissement, nombre de dessins stable (2 575 à 2 668 par image), pas de périphérique perdu.
Limites : L2 est resté environ 3 minutes dans le monde, dans une scène immobile, et Z partait d'une autre
sauvegarde. Les deux tournaient avec `INPLACE=2`, que le profil n'autorise plus avec l'attente tardive ; la part du
gain qui reste avec `INPLACE=1` reste à mesurer. Sous RADV l'attente tardive a perdu le périphérique (issue #184 du
fork) : `linux-amd` garde `0`.

Risques (aucun mesuré) :

- Le pilote épingle chaque page d'une région : les pages du fichier creux jamais touchées deviennent de la RAM,
  jusqu'à 4 Mio de marge autour de chaque demande, et des pages épinglées ne peuvent pas aller dans le swap.
- Le GPU lit ces tampons par le PCIe 3.0 au lieu de sa propre mémoire : les images peuvent ralentir même là où le
  processeur est soulagé.
- La mémoire privée de `VICTORY_INPLACE` 1/2 est ouverte aux adresses du titre lui-même : sous Wine le titre peut
  libérer ces pages pendant que le tas existe (pas d'erreur 87) ; le runtime lâche d'abord par son crochet de
  `VirtualFree`, mais un désengagement fait autrement laisserait le GPU sur les anciennes pages. Wine implémente
  aussi les write watches par protection de page : on ne sait pas si le pilote NVIDIA importe ces pages en lecture
  seule (le contrôle par région ne détecte un repli silencieux que là où les octets ne sont pas nuls).
- Entre la recherche de ce que montre une adresse du titre et l'usage du tampon, le titre peut y projeter
  d'autres pages ; la même fenêtre existe dans le chemin en place de Windows et dans le port de rendu 1.
- Les écritures du GPU par un tampon placé ne sont pas vues par les gardes des autres copies des mêmes pages (comme
  pour le port de rendu 1).

À mesurer : les lignes de l'auto-test (`in place views self-test:`), puis toutes les dix secondes les deux lignes
`title memory in place` / `view memory in place` (régions, Mo épinglés, tampons placés, raisons des refus, verdicts
du contrôle) ; face à une partie sans ces réglages : octets privés et working set du processus, temps processeur
par thread de nos workers, temps d'image, et l'image (une géométrie fausse ou un scintillement signifient une
mémoire périmée ou autre).

## Repris de M1LK (mesuré là-bas sous Windows, pas ici)

[3cvil/M1LK](https://github.com/3cvil/M1LK) (GPL-3.0-or-later) est un fork de VIctory réglé pour une RTX 4060
Laptop 8 Go, un i5-12500H et 16 Go sous Windows, avec un journal de 41 essais scriptés (médiane 4 à 5 i/s en
marchant, Series S, `--no-rt` ; le côté processeur est la limite, comme ici). Ses réglages s'appellent `M1LK_*` et
sont lus comme `VICTORY_*` en interne ; les nôtres gardent les noms `VICTORY_*`.

| Réglage | Ce qu'il fait | Mesure de M1LK | Ici |
| --- | --- | --- | --- |
| `VICTORY_SKIP_WC_BACK=1` | Ce que les shaders ont écrit dans une copie sur la carte d'une mémoire que le titre a réservée en write-combining (il ne la relit presque pas) n'est pas rapatrié dans la mémoire du titre ; les plages qui ne tiennent pas entières dans une telle réservation sont rapatriées comme avant. Des octets périmés sont possibles là où le processeur écrit une partie d'un morceau écrit par la carte. | essai 5 : retour 170 → 28 ms par image, médiane 2,8 → 3,6 i/s ; gardé dans tous les essais suivants | repris ; `linux-nvidia` le mettait à 1 jusqu'au 2026-11-29, désormais 0 : il rendait le monde blanc sur une GTX 1070 sous Linux |
| `VICTORY_NO_WATCHDOG=1` | Deux patchs vérifiés octet par octet (build 1.0.2.1 ; laissés tels quels, en le disant, si les octets diffèrent) empêchent le watchdog du titre de terminer la partie quand son thread principal reste bloqué environ 30 s. | actif par défaut dans le lanceur de M1LK ; ses essais de 20 minutes l'avaient. Un troisième patch (arrêter le thread du watchdog) y a été retiré : le titre n'affichait plus rien | repris ; actif dans `linux-nvidia` |
| lots d'effacement de 16 | Les effacements de cible de rendu et de profondeur à nombreux rectangles sont découpés en appels de 16 : le pilote NVIDIA sous Windows tue le processus à 64 ou plus | essai 8 (avec la correction de format plus bas) : plus de perte du périphérique | repris, tout GPU (même résultat) |
| `M1LK_LOWCOMMIT_BACKOFF=1` | Envois de textures différés et préparation anticipée plafonnée quand le commit est bas | essai 38 : 4,7 contre 4,5 i/s en marchant, pic de RAM -0,4 Go, dans le bruit | pas repris : notre base le fait déjà, par défaut (`victory-gpu/src/residency.rs` : `admit_texture_pass`, `allocation_error`, `prefetch_limit`) |
| `M1LK_COPY_PLAIN=1` | Les copies hôte lisent la mémoire du titre en place, un gestionnaire de fautes retombant sur la lecture par le noyau | essai 35 : copies 86 → 72 ms par image, mêmes i/s | pas repris : `VICTORY_SAFE_COPY` de notre base (par défaut, `safecopy.rs`) est la même idée |
| `M1LK_RAM_SWEEP`, `M1LK_RAM_TRIM_MB` | Délais d'inactivité plus courts pour les copies hôte dans les bandes de RAM Watch/High ; réduction des pools de listes inactives | pas de mesure isolée | pas repris : notre budget de fenêtres (`VICTORY_WINDOW_BUDGET_MB`, dans le profil) et `residency::pressured` couvrent les bandes ; réduire l'ensemble de travail fait peu sous Wine |
| `M1LK_SECTION_MB=2` | Mémoire physique en sections de 2 Mo | build fusionné (essai 4) | pas repris : M1LK lui-même le coupe sous Wine |
| `M1LK_TEXTURE_MIP_DROP*`, `M1LK_TEXTURE_MIP_CAP` | Retire les plus grands niveaux des textures (surfaces plus floues, moins de mémoire) | essais 1 à 4 avec d'autres changements ; pas de mesure isolée | pas repris tel quel : le `VICTORY_TEXTURE_MIP_DROP` sélectif de VIctory-Tux (plus bas) l'est, sur la mécanique des niveaux tenus de cet arbre |
| `--sparse-textures` | Pose `VICTORY_LEVELS_ON_DEMAND=1` | pas mesuré seul | déjà chez nous (`victory-gpu/src/tiles.rs`), désactivé par défaut |

Ce que M1LK a appris de la mémoire en place : son `M1LK_INPLACE=1` (essai 16) marchait à 2,6 i/s contre environ 4,
mais dans une scène plus lourde (10,6 k contre 5,9 k dessins par image), donc pas comparable ; l'image était
propre. Son tas de constantes en place (essais 22, 24, 39) ne s'est jamais enclenché (0 région : le tas est
découpé en sections) et n'a rien donné. Son détuilage sur la carte (essais 25, 40) a brouillé une disposition et
n'a pas réduit le temps des textures. La leçon qu'il en tire : la RAM libre au lancement prédit le résultat mieux
que n'importe lequel de ces réglages (bruit d'un essai à l'autre : environ 0,5 à 1 i/s).

### Image noire en Series S : ce que M1LK a trouvé

M1LK avait une image noire dans le monde en Series S, sans les menus (essai 9), corrigée à l'essai 10 par le commit
[1dd14db5](https://github.com/3cvil/M1LK/commit/1dd14db5) (« Series S picture »), après une correction de perte du
périphérique dans [485d2711](https://github.com/3cvil/M1LK/commit/485d2711) (essai 8) :

1. **Perte du périphérique (485d2711).** En Series S le titre dessine dans une cible plein écran R9G9B9E5, dans
   laquelle aucun GPU de PC ne dessine. M1LK la remplace par R11G11B10_FLOAT (les mêmes 32 bits par texel), ou
   RGBA16F, seulement quand la carte dit ne pas gérer l'original (`VICTORY_RGB9E5_HOST=0` le rétablit), et écarte
   les dessins d'un format de cible que l'hôte ne sait pas dessiner au lieu de perdre le périphérique. **La
   nôtre** remplace déjà R9G9B9E5 par RGBA16F (`victory-gpu/src/resource.rs` `target_format`), et le découpage des
   effacements venait avec ce commit (repris).
2. **Les deux plans présentés (1dd14db5).** La présentation Series S a deux plans, la scène et l'interface, lus
   avec un pas de 72 octets et composés. **La nôtre** le fait déjà (`compose.rs`, `queue.rs` `RetailPlane`,
   `VICTORY_PLANES`, actif par défaut).
3. **Le suréchantillonneur (1dd14db5).** En Series S le titre rend en 1280x720 et agrandit avec des passes de
   calcul FidelityFX livrées en code machine de la console (conteneurs `ACCC`) que M1LK ne savait pas encore
   traduire : leurs pipelines étaient écartés et l'image agrandie jamais écrite, donc le monde restait noir. M1LK a
   mis par défaut en Series S son propre suréchantillonneur hôte (`VICTORY_UPSCALER=spatial`, par une HLE de
   `amd_fidelityfx_loader_xbox.dll` : `victory-hle/src/modules/fidelityfx.rs`, `ffx_ours.rs`,
   `victory-gpu/src/upscale.rs`, `external.rs`). Plus tard (essai 11) il a traduit les shaders `ACCC` et utilisé
   le suréchantillonneur du titre à la place (`M1LK_UPSCALER=6`). **La nôtre** n'a pas de HLE FidelityFX (pas
   reprise : environ 1 500 lignes sur des API que notre base n'a pas, trop pour l'écrire sans compiler), mais elle
   traduit déjà les programmes de calcul `ACCC`/`FSPX` (`victory-shader/src/native.rs` `fspx_program`) et a le
   patch du sélecteur `VICTORY_UPSCALER=6|7` (`victory-loader/src/resolution.rs`).

Donc pour le monde noir avec l'interface visible de la GTX 1070 en mode Series S, les vérifications peu coûteuses
sont, dans l'ordre : le journal, pour des pipelines écartés ou en échec des shaders de calcul du
suréchantillonneur (un conteneur `ACCC`/`FSPX`) et pour des dessins écartés d'un format de cible non géré ; puis
un essai avec `--override VICTORY_UPSCALER=6` (le suréchantillonneur du titre à la place de FidelityFX) et un avec
`VICTORY_UPSCALER=7`. Une image avec `6` et pas sans lui désigne les passes FidelityFX, comme chez M1LK. Pas encore
essayé ici.

## Repris de VIctory-Tux (mesuré là-bas sous Linux avec NVIDIA, pas ici)

[itzwayago/VIctory-Tux](https://github.com/itzwayago/VIctory-Tux) (GPL-3.0-or-later, v0.2.0 à `c58a7e3`) fait
tourner VIctory sous Wine/Proton-CachyOS (ntsync) et vkd3d-proton 3.2 sur une RTX 2060 SUPER 8 Go (PCIe 3.0 x16,
BAR1 de 256 Mio, comme ici), un i5-11400F 6c/12t, 32 Go, NVIDIA 620.70. Ses mesures : `preparing` 76,7 → 20 à
24 ms par image, `desc heap sync` 35,1 → 3,4 ms, `copying back` 26,4 → 6,1 à 12,3 ms, 6,5 → 14 à 16 i/s en
moyenne. Sa base est un autre arbre de VIctory (avatarmanz/VIctory-7900XTX sur Marvisak), donc son code a été
adapté, pas copié. Rien ici n'a encore été compilé ni lancé.

| Réglage | Ce qu'il fait | Mesure de VIctory-Tux | Ici |
| --- | --- | --- | --- |
| `VICTORY_PORT_DESCRIPTORS=1` + crochets de copie de Wine | Le portage 2 du rendu enveloppe aussi `memcpy_s`, `memmove_s`, `RtlCopyMemory`, `RtlMoveMemory` et les copies que le titre demande par `GetProcAddress` ; une copie dans un enregistrement marque l'emplacement où elle commence ; un écrivain manqué hors du titre est nommé `module+décalage` | `desc heap sync` 15,1 → 3,4 ms, `desc asking` 9,5 → 0,1 ms, 0,00 enregistrement manqué par image (avec `EVERY=32 CHECK=2`) | repris (`victory-gpu/src/port_descriptors.rs`, `victory-hle/src/modules/kernel.rs`) ; actif dans `linux-nvidia` avec le budget de repli de cet arbre (16 pages toutes les 8 images) |
| `VICTORY_TEXBACK_ASYNC=1` | Les relectures de textures (les cartes d'eau que lit le processeur du titre) sont sorties de leur tampon par le thread qui atterrit les soumissions et détuilées dans la mémoire du titre par un thread à elles ; de plusieurs en attente pour une même texture, seule la plus récente est écrite | partie de la baisse du retour ci-dessus ; l'attente du verrou des mappages montait à 100-400 ms certaines images sur le thread d'atterrissage | repris, désactivé sauf `1` (actif par défaut là-bas) ; actif dans `linux-nvidia`. Le pool de tampons de relecture (`VICTORY_READBACK_POOL`) n'est pas repris |
| `VICTORY_TEXTURE_MIP_DROP=1`, `VICTORY_TEXTURE_MIP_DROP_MIN_SIZE=2048` | Les textures de 2048x2048 ou plus commencent un niveau plus bas sur la carte (jusqu'à 3 niveaux) ; visages, interface et cartes plus petites gardent tous leurs niveaux ; seulement avec les niveaux tenus actifs (par défaut) | son profil 8 Go : aucune texture refusée faute de place, mémoire de la carte stable ~7,8 → ~7,2 Go, images de jour et d'intérieur propres selon lui | repris (`victory-gpu/src/resource.rs`), désactivé sauf réglage ; actif dans `linux-nvidia` |
| `VICTORY_WAIT_RESIDENT=0` | Pas d'attente que la nouvelle mémoire soit résidente (Vulkan n'a pas de résidence) | 52,2 s d'attentes → 0 | déjà chez nous ; actif dans `linux-nvidia` |
| `VICTORY_CARD_BUFFERS_MIN_KB=256`, `VICTORY_CARD_BUFFERS_MB=1024` | Copies des tampons du titre sur la carte dès 256 Kio, jusqu'à 1 Gio | 0 refusé ; 64 Kio donnaient 6 fois plus de passes de hachage/comparaison et 128 refus | déjà chez nous ; dans `linux-nvidia` (au lieu de 1 Mio et 512 Mo) |
| `VICTORY_SKIP_WC_BACK=2` (leur `VICTORY_WC_NO_BACK=1`) | Les copies d'au moins `VICTORY_SKIP_WC_BACK_MIN_KB` (1024 sauf réglage ; 64 là-bas) entièrement en mémoire write-combining gardent les écritures des shaders sur la carte sans rien différer : ni instantané, ni hachage/comparaison sur la carte, ni rapatriement. `1` reste le saut du seul rapatriement de M1LK | partie de la baisse du retour ci-dessus, aucune perte du périphérique dans ses essais | repris comme second mode du réglage de M1LK, pas un second réglage ; `linux-nvidia` garde `1` (une perte du périphérique a été signalée avec le saut de comparaison de M1LK) |
| `VICTORY_MESH_DYN_COUNTS=1` | Les programmes mesh utilisent les nombres que demande leur `GS_ALLOC_REQ` (`m0 = sommets \| primitives << 12`) : comme le NGG de RDNA 2 jette les exports de primitive des lanes au-delà du nombre de primitives, et qu'un sommet au-delà du nombre de sommets ne contient rien, ces primitives sont éliminées. Dans la forme mesh, un `setMeshOutputCounts` dynamique ; **dans la forme compute du repli mesh (Pascal, à nous)** les nombres de la demande sont pris au même endroit et `emit_indices` écrit le 0 compacté pour une lane au-delà du nombre de primitives ou un coin au-delà du nombre de sommets (les emplacements partent éliminés par groupe comme avant) | mesuré là-bas avec de vrais mesh shaders seulement (ses « nombres dynamiques GS_ALLOC_REQ », avec `VICTORY_MESH_LAUNCH=0`) | repris, désactivé sauf `1` ; la partie repli est à nous, avec un test WARP/GPU (`emit/mesh_fallback_tests.rs`) ; **pas** dans `linux-nvidia` : personne n'a encore mesuré la forme de repli. À essayer en premier sur la GTX 1070 : les lanes au-delà du nombre peuvent exporter des indices résiduels, dessinés aujourd'hui en triangles parasites |
| `VICTORY_SLOT_BIAS=1` | Une vue de tampon brute ou structurée en dwords qui commence sur un dword mais hors des 16 octets est faite à son plancher de 16 octets sur la copie de son tampon, les octets au-delà (0/4/8/12) dans les bits 24..27 de son mot de la table des pas (bits de pas 30 → 24) ; les shaders traduits les ajoutent à leurs décalages (chargements bruts, structurés et formatés, la requête du nombre d'éléments). Sans lui une telle vue reçoit une copie de ses propres octets (`shadow::exact` : un tampon créé sous un verrou et rafraîchi à chaque image), faite depuis la passe du tas et les tables | vues hors des éléments de leur copie 1 984 → 1,3 par image (-99,94 %), passes de hachage/comparaison de la carte 187/363 → 12/56, plus de NaN HDR après sa correction v3 | repris (`victory-shader/src/emit/shader.rs`, `lower.rs` ; `victory-gpu/src/descriptor/host.rs`, `draw.rs`), désactivé sauf `1`, pris dans la clé du cache de shaders ; **pas** dans `linux-nvidia` (il change la traduction de tous les chargements de tampons et la fabrication des vues ; pas mesuré ici). Premier essai contre la passe du tas |
| `VICTORY_TABLE_NAMED_ONLY=1` | Une table de descripteurs faite à neuf ne contient que les emplacements que son programme peut lire (`victory_shader::emit::table_reads_of` : ses chargements scalaires de la table et les entrées que sa liste nomme ; tous là où l'un est lu à un décalage calculé ou choisi par des constantes racine), pas tous jusqu'à la dernière entrée. La nôtre met l'ensemble des emplacements dans la clé de la table (un autre programme qui lit d'autres emplacements a sa table à lui) au lieu du champ de bits par table rempli à la demande de VIctory-Tux | ~82 000 emplacements de tables non faits par image | repris sous cette forme plus simple (`victory-gpu/src/draw.rs`, `pipeline.rs`), désactivé sauf `1` ; **pas** dans `linux-nvidia`. Coûte plus d'emplacements dynamiques quand beaucoup de programmes partagent une table, et une seconde analyse de chaque programme à la création de son pipeline |
| `VICTORY_HEAP_ROUND=64` | La passe du tas revoit à chaque passe un 64e des emplacements de tampons non écrits au lieu d'un 16e | sa valeur par défaut dans le code ; mesuré pire (-17 %) seulement avec `VICTORY_LATE_WAIT=3` | repris comme réglage (16 par défaut, inchangé) ; une expérience |
| `VICTORY_SKIP_RT=1` | Les passes de lancer de rayons matériel (liste nommée, resserrée dans son `2936f3c`) laissées de côté sans le constructeur de structure ; pas les passes de sondes et de réflexions en espace écran ni celle des voxels | utilisé avec `nodxr` de vkd3d-proton sur NVIDIA | repris (`victory-gpu/src/pipeline/make.rs`), désactivé sauf `1` ; pas dans `linux-nvidia` (cet arbre laisse déjà de côté la résolution et l'activation des rayons sans constructeur) |

Pas repris, et pourquoi :

- La passe du tas elle-même (`heap_buffer_pass`, 123 à 130 ms des 165 à 178 ms de `preparing` dans notre essai
  sur i3-8100) : VIctory-Tux n'y a changé que son tour (plus haut), l'ordre de sa liste d'emplacements (triée, sans
  doublons) et tient les étendues par copie à jour emplacement par emplacement au lieu de les reconstruire à partir
  de ~80 000 plages à chaque passe ; son `mirror` est le nôtre. Son gain là vient de `VICTORY_SLOT_BIAS` (plus de
  copies `shadow::exact` sous un verrou) et du portage 2. Les étendues incrémentales ne sont pas reprises (quelques
  ms sur un thread au plus ; à faire une fois le reste mesuré).
- Le regroupement sans verrou `CopyBatch`, la `TextureQueue` à 3 niveaux, `mimalloc`, la recherche de morceaux en
  AVX2, les passes DXIL LICM et de repliement (`VICTORY_SHADER_OPT=447` : ici le masque est `& 127`, donc 447 vaut
  63, la valeur par défaut ; sans effet), `VICTORY_SPLIT_LDS_OPT` : d'autres bases de code, pas demandés ici.
- `VICTORY_ASYNC_SUBMIT=1` : le nôtre existe mais demande l'attente tardive du relais (`VICTORY_LATE_WAIT` étape 3
  ou le relais actif) ; `linux-nvidia` pose maintenant `VICTORY_LATE_WAIT=2`, relais actif par défaut, donc il
  pourrait démarrer, mais il n'est pas mesuré ici. VIctory-Tux le fait
  tourner avec `VICTORY_RELAY=2` et 3 threads d'atterrissage / 2 workers de pipelines sur 6 cœurs.
- `VICTORY_PORT_CONSTANTS=1` (portage 1 du rendu) : laissé coupé. VIctory-Tux a dû ajouter une sonde sous Wine
  (un tas sur une vue de section lisait des zéros sous RADV, le monde noir), et une mémoire du titre en pages
  privées que rien ne surveille a fait disparaître l'eau dans un autre fork. Le nôtre l'ouvre par une vue à nous
  (`inplace/wine.rs`), pas mesuré.
- `VICTORY_PORT_GUARD=1`, `VICTORY_PORT_JOURNAL=1` (portages 6 et 7) : actifs dans VIctory-Tux, mais son
  `watch.rs` diffère (registre des placeholders de Wine) ; pas mesurés chez nous, donc laissés en expérience
  (plus bas).

### Réglages NVIDIA et vkd3d-proton de VIctory-Tux

Pour NVIDIA il pose `DXVK_CONFIG="dxgi.hideNvidiaGpu = False"` (comme `linux-nvidia`),
`VKD3D_DISABLE_EXTENSIONS=VK_NV_raw_access_chains,VK_EXT_descriptor_heap` (blocages et mauvaise indexation des
descripteurs avec le pilote 620), `VKD3D_CONFIG=no_staggered_submit,force_static_cbv,memory_allocator_skip_clear,nodxr`,
`VKD3D_SWAPCHAIN_PRESENT_MODE=IMMEDIATE`, `PROTON_USE_NTSYNC=1`, `WINEFSYNC=1`, un `WINE_CPU_TOPOLOGY` tiré des
paires de cœurs jumeaux et un cache disque de shaders NVIDIA de 4 Gio. Rejetés là-bas : `single_queue` (-9 %),
`VKD3D_SWAPCHAIN_LATENCY_FRAMES=1`, `VICTORY_TABLE_CONSTANTS=1` (Xid 109), les listes Wave64 forcées (Xid 109).
Ses blocages Xid 109 venaient des listes Wave64 forcées et de passes expérimentales, pas des extensions.

Pour la GTX 1070 (pilote 580, Pascal) : `linux-nvidia` demande à vkd3d-proton `VKD3D_CONFIG=descriptor_heap`
(les 1 245 184 vues du titre). On ne sait pas ici si le pilote 580 expose `VK_EXT_descriptor_heap` ou
`VK_NV_raw_access_chains` : vérifier avec `vulkaninfo | grep -E "descriptor_heap|raw_access_chains"` avant de
recopier le `VKD3D_DISABLE_EXTENSIONS` de VIctory-Tux (si aucune n'apparaît, il ne change rien). `nodxr` vaut la
peine sur Pascal (DXR y est trop lent et le profil garde le constructeur coupé). Sur 4 threads sans SMT la
topologie des jumeaux est l'identité : `WINE_CPU_TOPOLOGY` n'apporte rien.

### Peu coûteux à essayer avec le build actuel (variables seules)

Ces réglages existent déjà dans l'arbre tel qu'il est compilé aujourd'hui (avant ce portage) :

- `--override VICTORY_WAIT_RESIDENT=0`, `--override VICTORY_CARD_BUFFERS_MIN_KB=256 --override
  VICTORY_CARD_BUFFERS_MB=1024` (les valeurs mémoire mesurées ci-dessus).
- `--override VICTORY_PORT_DESCRIPTORS=1` (sans les nouveaux crochets de copie : moins d'enregistrements
  signalés, plus de travail pour le repli).

Avec ce portage compilé, contre la passe du tas d'abord : `--override VICTORY_SLOT_BIAS=1`, puis
`--override VICTORY_TABLE_NAMED_ONLY=1`, puis `--override VICTORY_HEAP_ROUND=64`, un à la fois (les lignes
`heap buffers` et `preparing` du journal, et l'image).
- `--override VICTORY_PORT_GUARD=1 --override VICTORY_PORT_JOURNAL=1` (portages 6 et 7, côté processeur de la
  surveillance des écritures).
- `VKD3D_CONFIG=descriptor_heap,nodxr,no_staggered_submit,memory_allocator_skip_clear` et
  `VKD3D_SWAPCHAIN_PRESENT_MODE=IMMEDIATE` dans l'environnement.
- Pas `VICTORY_SHADER_OPT=447` (sans effet ici), ni `VICTORY_ASYNC_SUBMIT=1` (non mesuré avec le
  `VICTORY_LATE_WAIT=2` du profil).

## La mémoire à l'entrée du monde (essai 3, mesuré sur la GTX 1070 / i3-8100)

Avec vkd3d-proton master (`71cae09`, dxil-spirv `b540c8a`) construit à côté de `victory.exe`, aucun thread de
pipeline n'est mort et la file s'est vidée : le monde s'est dessiné, 1 271 à 2 481 dessins par image. En 30 s la
mémoire de la carte est passée de 2,3 à 7,3 Go sur 7,4, le pilote s'est rabattu sur la mémoire du PC, la RAM de 9,3 à
15,0 Go sur 15,5, les images ont pris 3 à 6 s et l'OOM killer du noyau a arrêté `victory.exe` (zram avait encore
7 Go libres). Cet essai annonçait 3840x2160 au titre (`VICTORY_OUTPUT` absent) : ses cibles de rendu étaient faites
pour une sortie 4K, pas 720p.

`VICTORY_MEMWATCH=1` (`victory-gpu/src/memwatch.rs`, désactivé par défaut) écrit chaque seconde la mémoire propre et
partagée de la carte, la mémoire du processus comptée par Linux (`/proc/self/status` lu par le `Z:` de Wine), la
mémoire disponible du PC et les ressources de l'hôte vivantes par sorte (textures que remplit le titre, cibles,
copies de tampons du titre) avec combien ont été faites et lâchées dans la seconde ; toutes les 10 s la pente de la
mémoire de la carte et du processus (fuite ou pic) et les formes de cibles qui tiennent le plus d'octets ; et chaque
cible à sa création (taille, format, octets, combien de cette forme vivantes et faites).

Prochain essai : `--override VICTORY_MEMWATCH=1 --override VICTORY_OUTPUT=1920x1080 --override
VICTORY_CARD_BUFFERS_MB=512 --override VICTORY_TEXTURE_ROOM_PERCENT=60`. Tout budget doit garder de la place pour
les ~2 850 exécutions indirectes encore abandonnées par image : elles prendront de la mémoire de carte quand elles
dessineront.

## Étage géométrique barycentrique pour les pipelines sommet/pixel ordinaires (2026-11-28 : les cheveux sont de nouveau dessinés en jeu)

L'essai du 2026-11-28 à 03:14 UTC refusait encore (`E_INVALIDARG`) 38 pipelines sommet/pixel ordinaires d'un
même vertex shader, `0260409b066ffdbe` (cheveux, lu dans la trace : signatures de `VICTORY_PIPELINE_TRACE=1`),
avec leurs pixel shaders. Ceux-ci lisent d'autres sommets : sur Pascal ils étaient traduits avec les
remplaçants (`VICTORYBARY`, `SV_PrimitiveID` pour la lecture) ; aucun vertex shader ne les écrit, et un tel
pipeline n'a pas de tampon du repli à lire.

Désormais (`VICTORY_BARY_GS`, actif sauf `0`), sur un hôte sans barycentriques, un tel pipeline reçoit :

- le pixel shader traduit d'une seconde façon, sommets 1 et 2 copiés par l'interface
  (`translate_with_vertex_copies` ; sa propre clé de cache), sur ce seul chemin ; le repli mesh garde la lecture ;
- un geometry shader généré par paire sommet/pixel (`victory_shader::emit::bary_gs`) : les sorties du vertex
  shader telles quelles, les poids à un par coin (deux flottants, interpolés dans le mode du pixel shader,
  perspective ou non), et des copies constantes des seuls registres que ce pixel shader lit aux sommets 1 ou 2,
  plus l'identifiant de primitive s'il en veut un. Triangles seulement (autres topologies refusées comme avant).

Tests écrits : vérifications du plan et du conteneur (`bary_gs_tests`), et un test d'image contre les
barycentriques natives de WARP pour une liste et un strip, perspective et noperspective, sur des sommets de w
différents (`barycentric_stage_draws_as_native_barycentrics`). Tous passent sur la GTX 1070 (vkd3d-proton master sous Wine), le 2026-11-28 (correction du 2026-11-28 : sous Wine, DXGI n'a pas de WARP, `EnumWarpAdapter` rend l'adaptateur matériel ; la moitié « WARP » de ces tests a donc tourné elle aussi sur la GTX 1070 : une seule implémentation, pas de vérification croisée). En jeu (essai de 01:04) : les cheveux sont dessinés, 41 pipelines « graphics + barycentrics »
faits, aucun refusé.

## Repli mesh : sortie dimensionnée par les comptes vus, élimination (2026-11-28, désactivés par défaut, non mesurés)

Désactivés tant qu'un essai de référence (`VICTORY_CARD_SPANS=1` et l'échantillonneur `/proc`) ne les a pas
mesurés (point c du plan d'optimisation) :

- `VICTORY_MESH_FIT=1` : une exécution mesh indirecte par le repli prend un tampon de sortie pour deux fois le
  plus grand compte de groupes vu (au moins 256, une puissance de deux, jamais plus que le plafond) au lieu des
  64 Mio entiers. Les plus grands comptes vus en jeu : 652 et 124 groupes (2 à 19 Mo). Les comptes arrivent un
  tour plus tard, de mots que le processeur lit déjà : aucun travail processeur nouveau.
- `VICTORY_MESH_CULL=1` : le compute shader du repli élimine chaque primitive dont les trois coins sont au-delà
  du même plan latéral (x ou y au-delà de +-w), après une barrière de groupe. Test d'image : aucun texel ne
  change (GTX 1070 (correction du 2026-11-28 : sous Wine, DXGI n'a pas de WARP, `EnumWarpAdapter` rend l'adaptateur matériel ; la moitié « WARP » de ces tests a donc tourné elle aussi sur la GTX 1070 : une seule implémentation, pas de vérification croisée)). Fait partie de la traduction (clé du cache).
- memwatch montre les tampons du repli sur leur propre ligne.

## Zéro copie à travers les sections : vues cousues (`VICTORY_INPLACE_STITCH=1`, 2026-11-28, désactivé par défaut, pas encore mesuré en jeu)

Avec `VICTORY_INPLACE=2` et `VICTORY_INPLACE_VIEWS=1`, l'essai run1 (2026-11-28) n'avait qu'environ 450 Mo de mémoire du
titre en place ; 470 fenêtres du titre étaient refusées comme « pas une seule suite d'une section » : leurs pages de
64 Kio viennent de plusieurs sections du pool de pages, ou d'une section dans le désordre, si bien qu'aucune partie
d'une de nos vues ne les tient dans l'ordre du titre, et elles restaient des copies (copies hôtes des tampons du
titre : 2,4 Go de mémoire PC épinglée vers la fin de l'essai). Avec `VICTORY_INPLACE_STITCH=1` (seulement avec
`VICTORY_INPLACE_VIEWS=1`, seulement sous Wine), une telle fenêtre reçoit une vue cousue : les morceaux du titre
(section, décalage, octets) sont mappés l'un après l'autre dans un espace réservé à nous (`VirtualAlloc2` +
`MapViewOfFile3` avec `MEM_REPLACE_PLACEHOLDER`) et le tout est ouvert comme UN seul tas
(`OpenExistingHeapFromAddress1`). Le GPU lit et écrit alors les pages du titre elles-mêmes. Le coût CPU n'est payé
qu'à la création d'une vue, rien par image. Une demande suivante à l'intérieur du même tronçon, tant que le titre y
montre les mêmes morceaux, reprend la même vue à son décalage. Le regard du GPU sur une nouvelle vue (`check`) est le
même que pour les régions : si l'hôte n'a pas importé la mémoire, `VICTORY_INPLACE_VIEWS` s'éteint pour l'essai. Les
vues cousues comptent dans `VICTORY_INPLACE_VIEWS_MB` (2048) avec les régions, sont oubliées quand une de leurs
sections s'en va, et leurs vues restent alors mappées (un tampon placé peut encore tenir le tas), comme nos vues de
sections entières. Quand le titre mappe d'autres pages à l'adresse, le tampon placé est lâché comme toute mémoire en
place.

Mesuré : faisabilité sur la GTX 1070 sous Wine avec vkd3d-proton master 71cae09, pages de deux sections dans le
désordre ouvertes comme un seul tas, lues et écrites par le GPU
(`warp_a_stitched_view_of_two_sections_opens_as_one_heap`) ; le chemin complet depuis des vues du titre sur deux
sections (`warp_scattered_title_memory_is_used_in_place_through_a_stitched_view`) ; les morceaux d'un tronçon
(`pieces_follow_the_title_views_and_join_runs_of_a_section`). À noter : les anciens tests GPU de la mémoire en place
utilisent `warp()`, qui demande l'adaptateur logiciel ; sous Wine `EnumWarpAdapter` rend la carte, donc ils sont
sautés sans un mot. Les nouveaux tests prennent la carte (`warp_or_card`) et disent quand ils sautent.

## Repli mesh : un seul tampon de sortie partagé (`VICTORY_MESH_SHARED=1`, 2026-11-28, désactivé par défaut, non mesuré)

Les essais A et A-fit montraient environ 110 listes hôtes gardant chacune un tampon du repli (~18 Mo) de leur
enregistrement à leur remise à zéro : ~2 Go de mémoire de carte, que `VICTORY_MESH_FIT` changeait à peine.
Avec `VICTORY_MESH_SHARED=1`, chaque liste inscrit un tampon de sortie et un tampon d'arguments partagés. C'est sûr
parce que l'hôte n'a qu'une file directe : les listes avec du travail du repli passent l'une après l'autre sur la
carte ; chaque passe prend le tampon de l'état commun par une transition explicite, qui attend le travail d'avant,
et chaque exécution écrit ce qu'elle lit. Une liste qui a besoin de plus fait un tampon partagé plus grand ; celles
qui avaient l'ancien le gardent jusqu'à leur remise à zéro. Tests : la logique de partage et de durée de vie
(`mesh_shared_tests`). Attendu : les ~2 Go du repli deviennent quelques dizaines de Mo. À mesurer.

## Changer des réglages pendant que le jeu tourne (`VICTORY_LIVE=<fichier>`, builds de diagnostic, 2026-11-29, pas encore lancé en jeu)

Un chargement depuis le disque dur prend environ 8 minutes, donc une session doit mesurer plusieurs réglages. Avec
`VICTORY_LIVE=<fichier>` (victory-gpu `live.rs`), le fichier est lu toutes les 2 secondes, à la fin d'une
présentation ; seules les lignes ajoutées après le démarrage comptent, chacune terminée par un saut de ligne :

- `VICTORY_<NOM>=<valeur>` change un réglage. Les changements d'une même lecture sont appliqués ensemble après
  l'atterrissage des vols en l'air, et notés `live switch <NOM>=<valeur>: ...` avec l'image (ou `... refused: <raison>`).
- `mark: <texte>` est noté `live mark: <texte>` avec l'image (associez un raccourci clavier qui en ajoute une).

| Changeable | Ce qui change |
| --- | --- |
| `VICTORY_SKIP_PIPELINES` | des hachages, `@<fichier>` qui les contient (par ex. les 48 de `skip-dathinel-48.txt`), ou vide ; par dessin |
| `VICTORY_AMBIENT`, `VICTORY_AMBIENT_AO`, `VICTORY_AMBIENT_SMOOTH` | le substitut de lumière indirecte ; par dispatch (ses passes sont créées quelle que soit la valeur de départ) |
| `VICTORY_SKIP_WC_BACK` | `0` ou `1` ; par morceau atterri. Armé, les réservations write-combining sont gardées dès le départ, donc `1` fonctionne s'il est allumé plus tard. Couper `1` laisse périmé ce qui a été sauté jusqu'à ce que les shaders le réécrivent |
| `VICTORY_MESH_FIT` | `0` ou `1` ; par exécution. Armé, le sixième mot du budget est toujours remis à zéro et renvoyé, et les deux formes du plan peuvent être créées, donc une liste enregistrée à cheval sur le changement reste cohérente ; au changement, les tampons partagés et de réserve du repli sont libérés pour que la nouvelle taille se voie tout de suite |

Fixés pour le run (refusés avec la raison) : `VICTORY_LATE_WAIT` (lu hors du verrou de soumission là où une
soumission part ou une barrière est attendue, et le relais, son étape et le niveau de `VICTORY_INPLACE` en sont
fixés au départ : un changement entre ces lectures pourrait laisser des vols que personne ne règle),
`VICTORY_RELAY`, `VICTORY_INPLACE`, `VICTORY_LAZY_BACK` (crochets posés au départ), `VICTORY_MESH_SHARED` (les
listes figent le tampon), `VICTORY_SKIP_WC_BACK=2` (demandé une fois par copie et gardé), et tout réglage qui entre
dans la clé du cache des shaders, les pools de workers et les budgets. Les listes que le titre enregistre au moment
du changement peuvent contenir des dessins des deux réglages ; chaque réglage changeable est décidé par dessin,
dispatch ou morceau atterri, donc les deux cas restent cohérents. Coût sans armement : aucun (le module n'est pas
dans les builds release) ; armé, une lecture de verrou par dessin pour la liste à sauter et une lecture de fichier
toutes les 2 s.

## Changements du profil et du retour des copies (2026-11-29)

- Vues de constantes racines d'octets écrits par un shader (`VICTORY_PLACE_CONSTANTS`, actif ; `0` = l'ancien
  remplissage par le processeur). Un CBV racine dont l'adresse dans la copie de l'hôte n'est pas alignée sur 256 octets
  était rempli depuis la mémoire du titre par le processeur à la soumission ; quand un shader plus tôt dans la file
  avait écrit ces octets, le fil de soumission attendait que les vols atterrissent. Essai M (GTX 1070, attente tardive
  2, lignes de reproche du build de diagnostic) : 150-180 ms par image pour une vue racine de 208 octets, 40-50 ms pour
  une de 400. La liste copie désormais les octets sur la carte à la place du dessin (comme pour les textures,
  `place_source`). Testé sur la 1070 ; pas encore mesuré dans le jeu.
- `linux-nvidia` active la mémoire sans copie : `VICTORY_INPLACE=1`, `VICTORY_INPLACE_VIEWS=1`,
  `VICTORY_INPLACE_STITCH=1` (essai Z : 14 minutes dans le monde, aucun plantage, mémoire épinglée du pilote
  4,5 -> 3,3 Go). Niveau 1, pas 2 : les tampons du titre en place ne vont pas avec l'attente tardive 2.
  `--override VICTORY_INPLACE=0` la coupe.
- `linux-nvidia` met `VICTORY_SKIP_WC_BACK=0` (était 1) : sauter le retour write-combining rendait le monde blanc au
  bout de quelques secondes ; l'essai A avec 0 a dessiné pendant 16 minutes.
- `VICTORY_AMBIENT_AO` prend une troisième valeur, `thin` (la compensation des occultants fins de XeGTAO) : la
  distance d'un occultant le long de la vue est étirée de `1 + thin` avant l'atténuation, si bien que les brins
  d'herbe devant le sol ne lui cachent plus tout son ciel (le sol devenait noir sous l'herbe chez Jason : les rayons
  sont coupés et le substitut est toute sa lumière). Test GPU sur la 1070 : un mur derrière des brins d'un pixel
  0,70 -> 0,98 d'un mur dégagé avec `thin` 4, le bord d'un coin toujours 0,78 ; 0 redonne l'ancien résultat au bit
  près. `linux-nvidia` met `1,1.5,4` ; il se change en direct (`VICTORY_LIVE`).
- Les écritures des shaders dans la mémoire du titre en place sont déclarées aux vols de l'attente tardive
  (`VICTORY_INPLACE_DECLARE`, actif ; `0` = comme avant) : une plage comme celle d'une relecture, si bien qu'une
  étape du processeur qui lit ces octets attend le vol ; rien n'est photographié ni recopié. Avec cela
  `VICTORY_INPLACE=2` (les tampons du titre en place aussi, les ~2 Go de copies de l'hôte de l'essai M) va avec
  `VICTORY_LATE_WAIT=2` et n'est plus pris comme 1. Testé sur la 1070
  (`in_place_writes_are_in_the_air_until_their_flight_lands`) ; pas mesuré en jeu, donc le profil reste à 1 :
  essayer `--override VICTORY_INPLACE=2`.
- Le bloc matériel de l'overlay dit quel chemin la carte prend : mesh natif ou repli en compute, barycentriques natives
  ou émulées.

## À mesurer d'abord (build diagnostics)

1. Exceptions des instructions propres à la console : la ligne `a console CPU instruction this CPU lacks` et les
   comptes par site. Patchés après la première faute : `clwb`, `monitorx`/`mwaitx`, les boucles `clzero`, et sur
   cette branche `rdpru`, les formes immédiates SSE4a et `rdpid r8..r15`. Encore émulés à chaque passage : `clzero`
   seul, les formes registre SSE4a et `rdpid` de rax..rdi (4 octets : trop courts pour un saut).
2. Les lignes de débogage `dstorage: last 5.0 s` : `mb_per_s`, `reading_workers`, `waiting`, avec et sans
   `VICTORY_DSTORAGE_HDD=1`.
3. Le processeur par thread (`VICTORY_PROFILE=<de>,<à>,<ms>,<fichier>`) : les threads du titre contre les nôtres.
4. Ensemble de travail et défauts de page : à 16 Go, la pagination vers le disque coûterait plus que tout le reste.

## Ensuite, dans l'ordre

1. Si l'étape 1 ci-dessus montre les formes de 4 octets chaudes : les patcher en déplaçant l'instruction suivante
   dans le stub (il faut un décodeur de longueurs et aucune cible de saut dans les octets déplacés).
2. Licence réglée : XCL est GPL-3.0-or-later depuis son commit 06f90c1 (2026-11-27, pull request #3002), donc
   `emulate` dans `victory-loader/src/console_insn.rs` (porté de `eh.rs` de XCL) peut rester. Le décodeur est de
   toute façon `console_decode.rs`, écrit d'après les encodages publics. Le code de XCL peut désormais être
   porté : sa mémoire unifiée sans copie (`crates/xcl/src/gpu/uma.rs`), son décodeur XMA2 et son émetteur DXIL
   direct.
3. Mesh shaders sur Pascal : le repli ci-dessus est en place ; le mesurer dans le jeu (nombres de dessins, temps
   d'image, coupes du plafond dans le journal) et comparer son image à celle d'une carte à mesh shaders.
4. Mémoire : plafonner les caches de shaders/pipelines et les tampons carte de la couche pour 16 Go.
