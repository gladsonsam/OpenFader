import 'dart:convert';

import 'package:shared_preferences/shared_preferences.dart';

import 'mixer_layers.dart';
import 'page_layout.dart' show PageLayout;
import 'strip_layout.dart';
import 'surface_layout.dart';

/// Everything a person can arrange on the mixer, as one immutable document.
///
/// [pages] says which channels are shown, [strips] how each type of strip
/// looks where a page has no layout of its own. [surfaces], [saved] and [looks]
/// belong to one mixer. A change makes a new document, so undo is a list of them.
class MixerSetup {
  final Map<StripKind, StripLayout> strips;
  final List<MixerLayer> pages;
  final Map<String, SurfaceLayout> surfaces;
  final Map<String, List<SavedSurface>> saved;

  /// Strips saved under a name.
  final Map<String, List<SavedStrips>> looks;

  const MixerSetup({
    this.strips = const {},
    this.pages = const [],
    this.surfaces = const {},
    this.saved = const {},
    this.looks = const {},
  });

  StripLayout strip(StripKind kind) => strips[kind] ?? StripLayout.standard;
  SurfaceLayout surface(String scope) =>
      surfaces[scope] ?? const SurfaceLayout();
  List<SavedSurface> savedFor(String scope) => saved[scope] ?? const [];
  List<SavedStrips> looksFor(String scope) => looks[scope] ?? const [];

  /// Pages a person made that this mixer shows.
  Iterable<MixerLayer> pagesFor(String scope) => pages.where(
    (page) => !page.builtIn && (page.scope == null || page.scope == scope),
  );

  MixerLayer? page(String scope, String id) =>
      pagesFor(scope).where((page) => page.id == id).firstOrNull;

  /// What was changed on a page that comes with the mixer.
  MixerLayer? builtIn(String scope, String id) => pages
      .where((page) => page.builtIn && page.scope == scope && page.id == id)
      .firstOrNull;

  MixerSetup copyWith({
    Map<StripKind, StripLayout>? strips,
    List<MixerLayer>? pages,
    Map<String, SurfaceLayout>? surfaces,
    Map<String, List<SavedSurface>>? saved,
    Map<String, List<SavedStrips>>? looks,
  }) => MixerSetup(
    strips: strips ?? this.strips,
    pages: pages ?? this.pages,
    surfaces: surfaces ?? this.surfaces,
    saved: saved ?? this.saved,
    looks: looks ?? this.looks,
  );

  static bool _same(MixerLayer a, MixerLayer b) =>
      a.id == b.id && a.scope == b.scope && a.builtIn == b.builtIn;

  /// Replace [page], or add it at the end.
  MixerSetup withPage(MixerLayer page) {
    final index = pages.indexWhere((other) => _same(other, page));
    return copyWith(
      pages: index < 0 ? [...pages, page] : ([...pages]..[index] = page),
    );
  }

  MixerSetup withoutPage(MixerLayer page) => copyWith(
    pages: [
      for (final other in pages)
        if (!_same(other, page)) other,
    ],
  );

  MixerSetup withSurface(String scope, SurfaceLayout surface) =>
      copyWith(surfaces: {...surfaces, scope: surface});

  MixerSetup withSaved(String scope, List<SavedSurface> list) =>
      copyWith(saved: {...saved, scope: list});

  MixerSetup withLooks(String scope, List<SavedStrips> list) =>
      copyWith(looks: {...looks, scope: list});

  /// Give [scope] a copy of what [sources] hold, best first. Lists are
  /// joined. Nothing [scope] already has is replaced.
  MixerSetup adopt(String scope, List<String> sources) {
    var next = this;
    if (!surfaces.containsKey(scope)) {
      final found = sources.map((s) => surfaces[s]).nonNulls.firstOrNull;
      if (found != null) next = next.withSurface(scope, found);
    }
    if (!saved.containsKey(scope)) {
      final joined = <SavedSurface>[];
      for (final item in sources.expand(savedFor)) {
        if (joined.any((other) => other == item)) continue;
        joined.add(
          item.named(
            _free(item.name, (name) => joined.any((o) => o.name == name)),
          ),
        );
      }
      if (joined.isNotEmpty) next = next.withSaved(scope, joined);
    }
    if (!looks.containsKey(scope)) {
      final joined = <SavedStrips>[];
      for (final item in sources.expand(looksFor)) {
        if (joined.any(
          (o) => jsonEncode(o.toJson()) == jsonEncode(item.toJson()),
        )) {
          continue;
        }
        joined.add(
          SavedStrips(
            _free(item.name, (name) => joined.any((o) => o.name == name)),
            item.strips,
          ),
        );
      }
      if (joined.isNotEmpty) next = next.withLooks(scope, joined);
    }
    final adopted = [...next.pages];
    if (!pages.any((page) => page.scope == scope)) {
      final joined = <MixerLayer>[];
      for (final source in sources) {
        for (final page in pages.where((page) => page.scope == source)) {
          final copy = page.copyWith(scope: scope);
          if (joined.contains(copy)) continue;
          if (page.builtIn) {
            if (!joined.any((other) => _same(other, copy))) joined.add(copy);
            continue;
          }
          joined.add(
            copy.copyWith(
              id: _free(copy.id, (id) => joined.any((o) => o.id == id)),
            ),
          );
        }
      }
      adopted.addAll(joined);
    }
    for (final (index, page) in adopted.indexed) {
      if (page.arrangements.containsKey(scope) ||
          page.scope != null && page.scope != scope) {
        continue;
      }
      final found = sources
          .map((source) => page.arrangements[_endpoint(source)])
          .nonNulls
          .firstOrNull;
      if (found == null) continue;
      adopted[index] = page.copyWith(
        arrangements: {...page.arrangements, scope: found},
      );
    }
    return next.copyWith(pages: adopted);
  }

  /// Stands for the mixer in a layout file.
  static const _anyMixer = 'mixer';

  /// Only what [scope] shows, without its name or address.
  MixerSetup share(String scope) => _only(scope, _anyMixer);

  /// This document with what [scope] shows replaced by a shared [layout].
  /// Other mixers keep their pages.
  MixerSetup withShared(MixerSetup layout, String scope) {
    final own = layout._only(_anyMixer, scope);
    return MixerSetup(
      strips: own.strips,
      pages: [
        for (final page in pages)
          if (page.scope != scope && !own.pages.any((o) => _same(o, page)))
            page,
        ...own.pages,
      ],
      surfaces: {...surfaces}
        ..remove(scope)
        ..addAll(own.surfaces),
      saved: {...saved}
        ..remove(scope)
        ..addAll(own.saved),
      looks: {...looks}
        ..remove(scope)
        ..addAll(own.looks),
    );
  }

  MixerSetup _only(String from, String to) => MixerSetup(
    strips: strips,
    pages: [
      for (final page in pages)
        if (page.scope == null || page.scope == from)
          page.copyWith(
            scope: page.scope == null ? null : to,
            arrangements: {to: ?page.arrangementFor(from)},
          ),
    ],
    surfaces: {to: ?surfaces[from]},
    saved: {to: ?saved[from]},
    looks: {to: ?looks[from]},
  );

  static String _free(String name, bool Function(String) taken) {
    var free = name;
    for (var n = 2; taken(free); n++) {
      free = '$name $n';
    }
    return free;
  }

  /// Arranged controls used to be filed under this list for an address.
  static String _endpoint(String scope) {
    final parts = scope.split(':');
    if (parts.length < 3 || parts[2].startsWith('name=')) return scope;
    return jsonEncode([parts[0], parts[1], parts.sublist(2).join(':')]);
  }

  static const key = 'openfader.layout.v2';

  /// The layout from before the last edit, opened file or deletion.
  static const previousKey = 'openfader.layout.previous';

  // Written by earlier versions. Read once and never changed.
  static const layersKey = 'openfader.layers.v1';
  static const stripKey = 'openfader.stripLayout.v1';
  static const viewsKey = 'openfader.mixerViews';
  static const surfaceKey = 'openfader.surface.v1';
  static const savedKey = 'openfader.savedSurfaces.v1';

  String encode() => jsonEncode({
    'strips': stripsToJson(strips),
    'pages': pages,
    'surfaces': {
      for (final entry in surfaces.entries) entry.key: entry.value.toJson(),
    },
    'saved': {
      for (final entry in saved.entries)
        entry.key: [for (final item in entry.value) item.toJson()],
    },
    'looks': {
      for (final entry in looks.entries)
        entry.key: [for (final item in entry.value) item.toJson()],
    },
  });

  /// How pages are arranged on other sizes of window, each with the page this
  /// was for. An earlier version that saves a layout leaves it out.
  static const sizesKey = 'openfader.layout.sizes';
  static String _place(MixerLayer page) => '${page.scope ?? ''} ${page.id}';

  /// Null when every page arranges itself.
  String? encodeSizes() {
    final kept = <String, Map<String, PageLayout>>{};
    for (final page in pages) {
      for (final MapEntry(:key, :value) in page.arrangements.entries) {
        if (value.sizesJson.isNotEmpty) {
          (kept[_place(page)] ??= {})[key] = value;
        }
      }
    }
    return kept.isEmpty ? null : jsonEncode(kept);
  }

  /// Puts back what [encodeSizes] kept, on pages that lost it.
  MixerSetup withSizes(String? raw) {
    Object? kept;
    try {
      kept = jsonDecode(raw ?? 'null');
    } on FormatException {
      return this;
    }
    if (kept is! Map) return this;
    var next = this;
    for (final page in pages) {
      final had = kept[_place(page)];
      if (had is! Map) continue;
      final found = {
        for (final MapEntry(:key, :value) in page.arrangements.entries)
          if (value.sizesJson.isEmpty)
            if (PageLayout.decode(had[key]) case final before?)
              // The page can have changed since.
              key: before.changedOn(before.madeOn, before, value),
      };
      if (found.isEmpty) continue;
      next = next.withPage(
        page.copyWith(arrangements: {...page.arrangements}..addAll(found)),
      );
    }
    return next;
  }

  static MixerSetup? decode(String? raw) {
    try {
      final data = jsonDecode(raw ?? 'null');
      if (data is! Map) return null;
      Iterable<MapEntry<String, Object?>> entries(Object? map) =>
          map is Map ? map.cast<String, Object?>().entries : const [];
      return MixerSetup(
        strips: stripsFromJson(data['strips']),
        pages: MixerLayer.decodeAll(data['pages']),
        surfaces: {
          for (final MapEntry(:key, :value) in entries(data['surfaces']))
            if (value is Map) key: SurfaceLayout.fromJson(value),
        },
        saved: {
          for (final MapEntry(:key, :value) in entries(data['saved']))
            key: SavedSurface.decodeAll(value),
        },
        looks: {
          for (final MapEntry(:key, :value) in entries(data['looks']))
            key: SavedStrips.decodeAll(value),
        },
      );
    } catch (_) {
      return null;
    }
  }

  /// The saved document, or one built from what earlier versions saved.
  static MixerSetup load(SharedPreferences prefs) {
    final saved = decode(prefs.getString(key));
    if (saved != null) return saved;
    Object? json(String key) {
      try {
        return jsonDecode(prefs.getString(key) ?? 'null');
      } catch (_) {
        return null;
      }
    }

    Map<String, Object?> scoped(String prefix) => {
      for (final key in prefs.getKeys())
        if (key.startsWith('$prefix.'))
          key.substring(prefix.length + 1): json(key),
    };

    final strip = StripLayout.tryDecode(prefs.getString(stripKey));
    return MixerSetup(
      strips: {
        if (strip != null)
          for (final kind in StripKind.values) kind: strip,
      },
      pages: [
        ...MixerLayer.decodeAll(json(layersKey)),
        for (final MapEntry(key: scope, value: views) in scoped(
          viewsKey,
        ).entries)
          if (views is List)
            for (final view in views)
              if (view is Map &&
                  view['id'] is String &&
                  view['name'] is String &&
                  view['strips'] is List)
                MixerLayer(
                  id: view['id'] as String,
                  name: view['name'] as String,
                  scope: scope,
                  channelKeys: (view['strips'] as List)
                      .whereType<String>()
                      .toSet()
                      .toList(growable: false),
                ),
      ],
      surfaces: {
        for (final MapEntry(:key, :value) in scoped(surfaceKey).entries)
          if (value is Map) key: SurfaceLayout.fromJson(value),
      },
      saved: {
        for (final MapEntry(:key, :value) in scoped(savedKey).entries)
          key: SavedSurface.decodeAll(value),
      },
    );
  }
}
