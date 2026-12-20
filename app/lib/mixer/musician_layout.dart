import '../core/layer_action.dart';

export '../core/layer_action.dart';

/// A local layer can store a separate surface for each mixer endpoint.
/// Bindings use stable provider keys. There are no commands in saved data.
enum MusicianControl { level, mute, shortcut }

typedef LayoutMix = ({String name, Set<String> sources});

/// A snapshot for the editor. [owner] changes when the live session or the
/// local access policy changes. Editing never holds a writable mixer handle.
class MusicianCatalog {
  final String endpoint;
  final Object owner;
  final String? activeMix;
  final Map<String, LayoutMix> mixes;
  final Set<String> mutes;
  final Future<LayerActionMenu> Function()? inspectActions;
  const MusicianCatalog({
    required this.endpoint,
    required this.owner,
    required this.activeMix,
    required this.mixes,
    required this.mutes,
    this.inspectActions,
  });

  bool supports(MusicianTile tile) {
    final mix = mixes[tile.mix];
    if (mix == null ||
        tile.actions.any((step) => step.field == LayerField.mute
            ? !mutes.contains(step.strip)
            : mixes['main']?.sources.contains(step.strip) != true)) {
      return false;
    }
    if (tile.control == MusicianControl.mute) return mutes.contains(tile.strip);
    if (tile.control == MusicianControl.shortcut && tile.strip == null) {
      return true;
    }
    return mix.sources.contains(tile.strip);
  }
}

class MusicianTile {
  final MusicianControl control;
  final String mix;
  final String? strip;
  final String caption;
  final List<LayerTarget> actions;
  final int x, y, width, height;

  const MusicianTile({
    required this.control,
    required this.mix,
    required this.strip,
    this.caption = '',
    this.actions = const [],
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
  int get minimumHeight => control == MusicianControl.level ? 3 : 1;

  static bool _key(String? key) =>
      key != null && key.isNotEmpty && key.length <= 128 && key.trim() == key;

  bool get valid =>
      _key(mix) &&
      (actions.isEmpty ||
          (control == MusicianControl.shortcut &&
              actions.length <=
                  MusicianLayout.columns * MusicianLayout.maxRows &&
              actions.every((step) => _key(step.strip) && step.field != LayerField.pan) &&
              actions.map((step) => step.strip).toSet().length ==
                  actions.length)) &&
      (_key(strip) || (control == MusicianControl.shortcut && strip == null)) &&
      (control != MusicianControl.mute || mix == 'main') &&
      (caption.isEmpty ||
          (control == MusicianControl.shortcut &&
              caption.length <= 32 &&
              !RegExp(r'[\x00-\x1f\x7f]').hasMatch(caption))) &&
      x >= 0 &&
      y >= 0 &&
      width >= 1 &&
      height >= minimumHeight &&
      right <= MusicianLayout.columns &&
      bottom <= MusicianLayout.maxRows;

  bool overlaps(MusicianTile other) =>
      x < other.right &&
      right > other.x &&
      y < other.bottom &&
      bottom > other.y;

  MusicianTile place({int? x, int? y, int? width, int? height}) => MusicianTile(
    control: control,
    mix: mix,
    strip: strip,
    caption: caption,
    actions: actions,
    x: x ?? this.x,
    y: y ?? this.y,
    width: width ?? this.width,
    height: height ?? this.height,
  );

  Map<String, Object> toJson() => {
    'control': control.name,
    'mix': mix,
    'strip': ?strip,
    if (caption.isNotEmpty) 'caption': caption,
    if (actions.isNotEmpty)
      'actions': [for (final step in actions) step.toStep()],
    'x': x,
    'y': y,
    'width': width,
    'height': height,
  };

  static MusicianTile? decode(Object? data) {
    if (data is! Map ||
        data['control'] is! String ||
        data['mix'] is! String ||
        (data.containsKey('strip') && data['strip'] is! String) ||
        (data.containsKey('caption') && data['caption'] is! String) ||
        !['x', 'y', 'width', 'height'].every((key) => data[key] is int)) {
      return null;
    }
    final control = MusicianControl.values
        .where((c) => c.name == data['control'])
        .firstOrNull;
    if (control == null) return null;
    final actions = <LayerTarget>[];
    if (data.containsKey('actions')) {
      final raw = data['actions'];
      if (raw is! List ||
          raw.isEmpty ||
          raw.length > MusicianLayout.columns * MusicianLayout.maxRows) {
        return null;
      }
      for (final value in raw) {
        final step = readLayerStep(value);
        if (step == null) return null;
        actions.add(step);
      }
    }
    final tile = MusicianTile(
      control: control,
      actions: orderedSteps(actions),
      mix: data['mix'] as String,
      strip: data['strip'] as String?,
      caption: data['caption'] as String? ?? '',
      x: data['x'] as int,
      y: data['y'] as int,
      width: data['width'] as int,
      height: data['height'] as int,
    );
    return tile.valid ? tile : null;
  }
}

class MusicianLayout {
  static const columns = 4;
  static const maxRows = 12;
  final List<MusicianTile> tiles;

  MusicianLayout(Iterable<MusicianTile> tiles)
    : tiles = List.unmodifiable(tiles);

  int get rows =>
      tiles.fold(0, (size, tile) => size < tile.bottom ? tile.bottom : size);

  bool fits(MusicianTile tile, {int? replacing}) =>
      tile.valid &&
      !tiles.indexed.any(
        (entry) => entry.$1 != replacing && entry.$2.overlaps(tile),
      );

  bool get valid =>
      tiles.isNotEmpty &&
      tiles.length <= columns * maxRows &&
      tiles.indexed.every((entry) => fits(entry.$2, replacing: entry.$1));

  Map<String, Object> toJson() => {
    'version': tiles.any((tile) => tile.actions.any((a) => a.field == LayerField.fader))
        ? 3
        : tiles.any((tile) => tile.actions.isNotEmpty) ? 2 : 1,
    'tiles': tiles.map((t) => t.toJson()).toList(),
  };

  static MusicianLayout? decode(Object? data) {
    if (data is! Map ||
        data['version'] is! int ||
        !const {1, 2, 3}.contains(data['version']) ||
        data['tiles'] is! List) {
      return null;
    }
    final rows = data['tiles'] as List;
    if (rows.isEmpty || rows.length > columns * maxRows) return null;
    final tiles = <MusicianTile>[];
    for (final row in rows) {
      final tile = MusicianTile.decode(row);
      if (tile == null ||
          data['version'] == 1 && tile.actions.isNotEmpty ||
          data['version'] != 3 && tile.actions.any((step) => step.field != LayerField.mute)) {
        return null;
      }
      tiles.add(tile);
    }
    final layout = MusicianLayout(tiles);
    return layout.valid ? layout : null;
  }
}
