import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show listEquals;

import '../core/layer_action.dart';
import 'custom_buttons.dart';
import 'page_fit.dart' show PageSize;

export '../core/layer_action.dart';

/// A local layer can store a separate surface for each mixer endpoint.
/// Bindings use stable provider keys. There are no commands in saved data.
///
/// The first three belong to one mix. The others show the mix that is open.
enum PieceKind {
  level('Fader', least: (3, 8), normal: (3, 24)),
  mute('Mute', least: (2, 3), normal: (3, 4)),
  shortcut('Button', least: (2, 3), normal: (3, 4)),

  /// A whole strip, with the rows strips have on this page.
  strip('Strip', least: (3, 8), normal: (3, 24)),
  fader('Fader', least: (3, 8), normal: (3, 24)),

  /// One fader for several channels, in the mix that is open.
  group('Group', least: (3, 8), normal: (3, 24)),
  meter('Meter', least: (2, 4), normal: (3, 12)),

  /// The levels of all channels.
  meters('All meters', least: (6, 2), normal: (12, 3)),
  eq('EQ', least: (3, 4), normal: (6, 8)),
  button('Button', least: (2, 3), normal: (3, 4));

  final String label;

  /// Columns and rows of the smallest and of a new one.
  final (int, int) least, normal;
  const PieceKind(this.label, {required this.least, required this.normal});

  /// How small one can be made. [least] is what a saved page may have.
  (int, int) get smallest => switch (this) {
    meters => (6, 3),
    eq => (3, 5),
    _ => least,
  };

  bool get ofMix => this == level || this == mute || this == shortcut;

  /// Has words to read and is tapped.
  bool get isButton => this == mute || this == shortcut || this == button;

  /// Shows one channel.
  bool get ofChannel =>
      this != meters && this != button && this != shortcut && this != group;
}

typedef LayoutMix = ({String name, Set<String> sources});

/// A snapshot for the editor. [owner] changes when the live session or the
/// local access policy changes. Editing never holds a writable mixer handle.
class PieceCatalog {
  final String endpoint;
  final Object owner;
  final String? activeMix;
  final Map<String, LayoutMix> mixes;
  final Set<String> mutes;
  final Future<LayerActionMenu> Function()? inspectActions;
  const PieceCatalog({
    required this.endpoint,
    required this.owner,
    required this.activeMix,
    required this.mixes,
    required this.mutes,
    this.inspectActions,
  });

  bool supports(PagePiece tile) {
    final mix = mixes[tile.mix];
    if (mix == null ||
        tile.actions.any(
          (step) => step.field == LayerField.mute
              ? !mutes.contains(step.strip)
              : mixes['main']?.sources.contains(step.strip) != true,
        )) {
      return false;
    }
    if (tile.control == PieceKind.mute) return mutes.contains(tile.strip);
    if (tile.control == PieceKind.shortcut && tile.strip == null) {
      return true;
    }
    return mix.sources.contains(tile.strip);
  }
}

class PagePiece {
  final PieceKind control;
  final String mix;
  final String? strip;
  final String caption;
  final List<LayerTarget> actions;

  /// What a [PieceKind.button] does.
  final CustomButton? button;

  /// The channels of a [PieceKind.group].
  final List<String> members;

  /// Which screen of the page it is on, and where.
  final int screen;
  final int x, y, width, height;

  const PagePiece({
    required this.control,
    this.mix = '',
    this.strip,
    this.caption = '',
    this.actions = const [],
    this.button,
    this.members = const [],
    this.screen = 0,
    required this.x,
    required this.y,
    required this.width,
    required this.height,
  });

  String actionTitle(String fallback, String Function(String) stripName) {
    if (caption.isNotEmpty) return caption;
    if (actions.length == 1) return stripName(actions.single.strip);
    return fallback;
  }

  bool get singleLevel =>
      actions.length == 1 && actions.single.field == LayerField.fader;

  String actionCaption(String main) {
    if (actions.length == 1) return actions.single.target.label;
    if (!actions.any((step) => step.field == LayerField.fader)) {
      return 'MUTES · ${actions.length}';
    }
    return actions.any((step) => step.field == LayerField.mute)
        ? '$main + MUTE'
        : '$main · ${actions.length}';
  }

  int get right => x + width;
  int get bottom => y + height;

  static bool _key(String? key) =>
      key != null && key.isNotEmpty && key.length <= 128 && key.trim() == key;

  bool get valid => _bound && _placed;

  bool get _bound =>
      (control.ofMix ? _key(mix) : mix.isEmpty) &&
      (actions.isEmpty ||
          (control == PieceKind.shortcut &&
              actions.length <= PageLayout.maxActions &&
              actions.every(
                (step) => _key(step.strip) && step.field != LayerField.pan,
              ) &&
              actions.map((step) => step.strip).toSet().length ==
                  actions.length)) &&
      (control.ofChannel
          ? _key(strip)
          : strip == null || control == PieceKind.shortcut && _key(strip)) &&
      (control != PieceKind.mute || mix == 'main') &&
      (control == PieceKind.button) == (button != null) &&
      (control == PieceKind.group) == members.isNotEmpty &&
      members.length <= PageLayout.maxActions &&
      members.every(_key) &&
      members.toSet().length == members.length &&
      (caption.isEmpty ||
          ((control == PieceKind.shortcut || control == PieceKind.group) &&
              caption.length <= 32 &&
              !RegExp(r'[\x00-\x1f\x7f]').hasMatch(caption)));

  bool get _placed =>
      screen >= 0 &&
      screen < PageLayout.maxScreens &&
      x >= 0 &&
      y >= 0 &&
      width >= control.least.$1 &&
      height >= control.least.$2 &&
      right <= PageLayout.columns &&
      bottom <= PageLayout.rows;

  bool overlaps(PagePiece other) =>
      screen == other.screen &&
      x < other.right &&
      right > other.x &&
      y < other.bottom &&
      bottom > other.y;

  PagePiece place({int? screen, int? x, int? y, int? width, int? height}) =>
      _copy(screen: screen, x: x, y: y, width: width, height: height);

  /// The same place with another kind of control, as large as that needs.
  PagePiece withControl(PieceKind control, {String mix = ''}) {
    final width = math.max(this.width, control.smallest.$1);
    final height = math.max(this.height, control.smallest.$2);
    return PagePiece(
      control: control,
      mix: mix,
      strip: strip,
      screen: screen,
      x: math.min(x, PageLayout.columns - width),
      y: math.min(y, PageLayout.rows - height),
      width: width,
      height: height,
    );
  }

  PagePiece withButton(CustomButton button) => _copy(button: button);

  PagePiece withGroup({List<String>? members, String? caption}) =>
      _copy(members: members, caption: caption);

  PagePiece _copy({
    CustomButton? button,
    List<String>? members,
    String? caption,
    int? screen,
    int? x,
    int? y,
    int? width,
    int? height,
  }) => PagePiece(
    control: control,
    mix: mix,
    strip: strip,
    caption: caption ?? this.caption,
    actions: actions,
    button: button ?? this.button,
    members: members ?? this.members,
    screen: screen ?? this.screen,
    x: x ?? this.x,
    y: y ?? this.y,
    width: width ?? this.width,
    height: height ?? this.height,
  );

  Map<String, Object> get _shown => {
    'control': control.name,
    if (mix.isNotEmpty) 'mix': mix,
    'strip': ?strip,
    if (caption.isNotEmpty) 'caption': caption,
    if (actions.isNotEmpty)
      'actions': [for (final step in actions) step.toStep()],
    'button': ?button?.toJson(),
    if (members.isNotEmpty) 'members': members,
  };

  /// The same for two pieces that differ only in where they are.
  String get what => jsonEncode(_shown);

  Map<String, Object> toJson() => {
    ..._shown,
    if (screen != 0) 'screen': screen,
    'x': x,
    'y': y,
    'width': width,
    'height': height,
  };

  /// The place is not checked here: an older layout has another grid.
  static PagePiece? _decode(Object? data) {
    if (data is! Map ||
        data['control'] is! String ||
        ![
          'mix',
          'strip',
          'caption',
        ].every((key) => !data.containsKey(key) || data[key] is String) ||
        !['x', 'y', 'width', 'height'].every((key) => data[key] is int)) {
      return null;
    }
    final control = PieceKind.values
        .where((c) => c.name == data['control'])
        .firstOrNull;
    if (control == null) return null;
    final actions = <LayerTarget>[];
    if (data.containsKey('actions')) {
      final raw = data['actions'];
      if (raw is! List || raw.isEmpty || raw.length > PageLayout.maxActions) {
        return null;
      }
      for (final value in raw) {
        final step = readLayerStep(value);
        if (step == null) return null;
        actions.add(step);
      }
    }
    final tile = PagePiece(
      control: control,
      actions: orderedSteps(actions),
      mix: data['mix'] as String? ?? '',
      strip: data['strip'] as String?,
      caption: data['caption'] as String? ?? '',
      button: CustomButton.decodeAll([data['button']]).firstOrNull,
      members: switch (data['members']) {
        final List keys => List.unmodifiable(keys.whereType<String>()),
        _ => const [],
      },
      screen: data['screen'] is int ? data['screen'] as int : 0,
      x: data['x'] as int,
      y: data['y'] as int,
      width: data['width'] as int,
      height: data['height'] as int,
    );
    return tile._bound ? tile : null;
  }
}

/// A page someone built: pieces on one or more screens side by side. Every
/// screen has the same grid, however large it is drawn, so a piece keeps its
/// place on every device.
class PageLayout {
  static const columns = 12, rows = 24;
  static const maxScreens = 48;
  static const maxActions = 48;
  static const version = 4;
  final List<PagePiece> tiles;

  /// Whether the main strip stays beside the screens.
  final bool main;

  /// The size of window it was made on, which its own pieces are for.
  final PageSize madeOn;

  /// The pieces on other sizes, where someone arranged them there. A size
  /// that is not here arranges the page by itself.
  final Map<PageSize, List<PagePiece>> sizes;

  PageLayout(
    Iterable<PagePiece> tiles, {
    this.main = true,
    this.madeOn = PageSize.computer,
    this.sizes = const {},
  }) : tiles = List.unmodifiable(tiles);

  /// The strips of a page as they are in a row, four to a screen. Null is an
  /// empty place between them.
  factory PageLayout.fromStrips(List<String?> strips) {
    final (width, height) = PieceKind.strip.normal;
    final across = columns ~/ width;
    return PageLayout([
      for (final (i, strip) in strips.take(maxScreens * across).indexed)
        if (strip != null)
          PagePiece(
            control: PieceKind.strip,
            strip: strip,
            screen: i ~/ across,
            x: i % across * width,
            y: 0,
            width: width,
            height: height,
          ),
    ]);
  }

  int get screens => tiles.fold(0, (n, tile) => math.max(n, tile.screen + 1));

  Iterable<PagePiece> on(int screen) =>
      tiles.where((tile) => tile.screen == screen);

  /// Every strip the pieces need, each once.
  List<String> get strips => {
    for (final tile in tiles) ...[
      ?tile.strip,
      for (final step in tile.actions) step.strip,
      ...tile.members,
    ],
  }.toList(growable: false);

  bool fits(PagePiece tile, {int? replacing}) =>
      tile.valid &&
      !tiles.indexed.any(
        (entry) => entry.$1 != replacing && entry.$2.overlaps(tile),
      );

  PageLayout withTiles(Iterable<PagePiece> tiles, {bool? main}) =>
      PageLayout(tiles, main: main ?? this.main, madeOn: madeOn, sizes: sizes);

  /// The same page with [tiles] on [size], or arranged by itself there.
  PageLayout withSize(PageSize size, List<PagePiece>? tiles) => PageLayout(
    this.tiles,
    main: main,
    madeOn: madeOn,
    sizes: {...sizes}
      ..remove(size)
      ..addAll({size: ?tiles}),
  );

  /// This page after [next] took the place of what it [shown] on [size]. A
  /// change on a phone stays there. One on a wide window, or on the size the
  /// page was made on, is made to the page: what comes and goes there does so
  /// on the other sizes too, and what is left keeps its place on them.
  PageLayout changedOn(PageSize size, PageLayout shown, PageLayout next) {
    final same = listEquals(shown.tiles, next.tiles);
    if (size != madeOn && size != PageSize.computer) {
      final page = same ? this : withSize(size, next.tiles);
      return PageLayout(
        page.tiles,
        main: next.main,
        madeOn: madeOn,
        sizes: page.sizes,
      );
    }
    if (same) return withTiles(tiles, main: next.main);
    return PageLayout(
      next.tiles,
      main: next.main,
      madeOn: size,
      sizes: {
        for (final MapEntry(key: other, value: there) in {
          ...sizes,
          if (size != madeOn) madeOn: tiles,
        }.entries)
          if (other != size) other: _follow(other, there, tiles, next.tiles),
      },
    );
  }

  /// [there] after the page went from [before] to [after].
  static List<PagePiece> _follow(
    PageSize size,
    List<PagePiece> there,
    List<PagePiece> before,
    List<PagePiece> after,
  ) {
    final gone = [for (final tile in before) tile.what];
    final added = [
      for (final tile in after)
        if (!gone.remove(tile.what)) tile,
    ];
    if (gone.isEmpty && added.isEmpty) return there;
    var layout = PageLayout(there);
    int at(String what) => layout.tiles.indexWhere((tile) => tile.what == what);
    // One that became another keeps its place.
    if (gone.length == 1 && added.length == 1) {
      final index = at(gone.single);
      if (index < 0) return there;
      final old = layout.tiles[index];
      final (width, height) = added.single.control.smallest;
      final next = added.single.place(
        screen: old.screen,
        x: math.min(old.x, columns - math.max(old.width, width)),
        y: math.min(old.y, rows - math.max(old.height, height)),
        width: math.max(old.width, width),
        height: math.max(old.height, height),
      );
      if (layout.fits(next, replacing: index)) {
        return layout.replace(index, next).tiles;
      }
    }
    for (final what in gone) {
      final index = at(what);
      if (index >= 0) {
        layout = layout.withTiles([...layout.tiles]..removeAt(index));
      }
    }
    for (final tile in added) {
      final (_, height) = tile.control.normal;
      final next = layout.free(
        size == PageSize.side && tile.height < height
            ? tile.place(x: 0, y: 0, height: height)
            : tile,
      );
      if (next != null) layout = layout.withTiles([...layout.tiles, next]);
    }
    return layout.tiles;
  }

  PageLayout replace(int index, PagePiece tile) =>
      withTiles([...tiles]..[index] = tile);

  /// The free place nearest to [tile] on its screen, not further away than a
  /// strip is wide.
  PagePiece? near(PagePiece tile, {int? replacing}) {
    PagePiece? best;
    var least = 1 << 20;
    for (var dx = -2; dx <= 2; dx++) {
      for (var dy = -4; dy <= 4; dy++) {
        // A column is about as wide as two rows are high.
        final far = 4 * dx * dx + dy * dy;
        if (far >= least) continue;
        final next = tile.place(x: tile.x + dx, y: tile.y + dy);
        if (!fits(next, replacing: replacing)) continue;
        best = next;
        least = far;
      }
    }
    return best;
  }

  /// [tile] at the first free place, looking at the screen [from] first. Null
  /// when the page is full.
  PagePiece? free(PagePiece tile, {int from = 0}) {
    final count = math.min(screens + 1, maxScreens);
    for (final screen in [
      for (var i = from; i < count; i++) i,
      for (var i = 0; i < math.min(from, count); i++) i,
    ]) {
      for (var y = 0; y <= rows - tile.height; y++) {
        for (var x = 0; x <= columns - tile.width; x++) {
          final next = tile.place(screen: screen, x: x, y: y);
          if (fits(next)) return next;
        }
      }
    }
    return null;
  }

  /// Without the empty screen [screen]; the ones after it move up.
  PageLayout withoutScreen(int screen) => withTiles([
    for (final tile in tiles)
      tile.screen > screen ? tile.place(screen: tile.screen - 1) : tile,
  ]);

  /// Buttons that open a page follow it to its new key.
  PageLayout withPageKeys(Map<String, String> keys) {
    List<PagePiece> moved(List<PagePiece> tiles) => [
      for (final tile in tiles)
        switch (tile.button) {
          final button? => tile.withButton(button.withPageKeys(keys)),
          null => tile,
        },
    ];
    return PageLayout(
      moved(tiles),
      main: main,
      madeOn: madeOn,
      sizes: {
        for (final MapEntry(:key, :value) in sizes.entries) key: moved(value),
      },
    );
  }

  Map<String, Object> toJson() => {
    'version': version,
    if (!main) 'main': false,
    'tiles': [for (final tile in tiles) tile.toJson()],
    // An earlier version leaves these out and shows the pieces above.
    ...sizesJson,
  };

  /// What is only for other sizes. Empty for most pages.
  Map<String, Object> get sizesJson => {
    if (madeOn != PageSize.computer) 'madeOn': madeOn.name,
    if (sizes.isNotEmpty)
      'sizes': {
        for (final MapEntry(:key, :value) in sizes.entries)
          key.name: {
            'version': version,
            'tiles': [for (final tile in value) tile.toJson()],
          },
      },
  };

  /// This page with what [sizesJson] had.
  PageLayout withSizes(Map data) {
    final sizes = data['sizes'];
    return PageLayout(
      tiles,
      main: main,
      madeOn:
          PageSize.values
              .where((size) => size.name == data['madeOn'])
              .firstOrNull ??
          PageSize.computer,
      sizes: {
        if (sizes is Map)
          for (final size in PageSize.values)
            size: ?decode(sizes[size.name])?.tiles,
      },
    );
  }

  static PageLayout? decode(Object? data) {
    if (data is! Map || data['version'] is! int || data['tiles'] is! List) {
      return null;
    }
    final from = data['version'] as int;
    final raw = data['tiles'] as List;
    if (from < 1 || from > version || raw.length > columns * rows) return null;
    final read = [for (final row in raw) ?PagePiece._decode(row)];
    if (from < version) return read.isEmpty ? null : _upgrade(read);
    // One piece that cannot be read never loses the rest.
    var layout = PageLayout(const [], main: data['main'] != false);
    for (final tile in read) {
      if (layout.fits(tile)) {
        layout = layout.withTiles([...layout.tiles, tile]);
      }
    }
    return data['sizes'] == null && data['madeOn'] == null
        ? layout
        : layout.withSizes(data);
  }

  /// Earlier versions had one tall grid of four columns that scrolled. Its rows
  /// go to screens in the same order, and every control stays.
  static PageLayout _upgrade(List<PagePiece> old) {
    const wide = columns ~/ 4;
    final last = old.fold(1, (n, tile) => math.max(n, tile.bottom));
    final scale = rows ~/ last.clamp(3, 6), most = rows ~/ scale;
    final tiles = <PagePiece?>[...old.map((_) => null)];
    PageLayout placed() => PageLayout(tiles.nonNulls, main: false);
    var top = 0, screen = 0;
    while (top < last) {
      // Turn to the next screen where no control is cut in two.
      final cuts = [
        for (var y = top + 1; y <= last; y++)
          if (!old.any((tile) => tile.y < y && tile.bottom > y)) y,
      ];
      final end = cuts.lastWhere(
        (y) => y <= top + most,
        orElse: () => cuts.first,
      );
      final whole = end - top <= most;
      for (final (i, tile) in [
        ...old.indexed.where((e) => e.$2.y >= top && e.$2.y < end),
      ]..sort((a, b) => (a.$2.y * 4 + a.$2.x) - (b.$2.y * 4 + b.$2.x))) {
        final (least, short) = tile.control.least;
        final moved = tile.place(
          screen: screen,
          x: tile.x * wide,
          y: (tile.y - top) * scale,
          width: (tile.width * wide).clamp(least, columns),
          height: (tile.height * scale).clamp(short, rows),
        );
        final layout = placed();
        tiles[i] = whole && layout.fits(moved)
            ? moved
            : layout.free(moved.place(x: 0, y: 0), from: screen);
      }
      top = end;
      screen = math.max(screen + 1, placed().screens);
    }
    return placed();
  }
}
