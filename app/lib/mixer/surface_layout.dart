import 'dart:convert';

import 'package:flutter/foundation.dart' show listEquals;

import 'custom_buttons.dart';
import 'strip_layout.dart';

/// Keys for the toolbar and the sidebar. All but [tools] are also in Tools, so
/// one that is in neither place is not lost.
enum BarItem {
  solo('Clear solos', 'Solo off'),
  effects('Effects'),
  settings('Settings'),
  tools('Tools'),
  meters('Meters'),
  monitor('Monitor'),
  scenes('Scenes'),
  routing('Routing'),
  recorder('Recorder'),
  talkback('Talkback'),
  mixTools('Mix tools'),
  names('Channel names', 'Names'),
  channels('Several channels', 'Several'),
  setups('Setups'),
  connections('Connections', 'Connect'),
  layout('Edit layout', 'Layout');

  final String label;
  final String? _short;
  const BarItem(this.label, [this._short]);

  /// Under a small tile.
  String get caption => _short ?? label;

  static List<BarItem> _decode(Object? names) => [
    if (names is List)
      for (final name in names)
        ?values.where((v) => v.name == name).firstOrNull,
  ];

  /// The first [room] of [items]. The rest is in Tools, which always stays.
  static List<BarItem> fit(List<BarItem> items, int room) {
    if (items.length <= room) return items;
    final first = items.take(room).toList();
    if (items.contains(tools) && !first.contains(tools)) {
      if (first.isNotEmpty) first.removeLast();
      first.add(tools);
    }
    return first;
  }
}

/// Parts of the sidebar, in the order it starts with.
enum RailSection {
  groups('Mute groups'),
  pages('Pages'),
  outputs('Outputs');

  final String label;
  const RailSection(this.label);

  static List<RailSection> order(Iterable<RailSection> first) =>
      {...first, ...values}.toList(growable: false);
}

/// Where the meters of all channels are on the mixer.
enum MeterBarPlace {
  off('Off'),
  top('Top'),
  bottom('Bottom');

  final String label;
  const MeterBarPlace(this.label);
}

/// Local presentation only. Never persist audio values or access grants here.
class SurfaceLayout {
  static const minWidth = 52;
  static const maxWidth = 240;

  /// Strip width in points. 0 is automatic.
  static int cleanWidth(Object? width) =>
      width is num && width.isFinite && width > 0
      ? width.round().clamp(minWidth, maxWidth)
      : 0;
  final int width;
  final List<String> pins;
  final bool groups;
  final bool filters;

  /// Where pages without a place in [pageOrder] go.
  final bool layersFirst;

  /// Keys of pages in the order chosen by hand.
  final List<String> pageOrder;
  final List<RailSection> sections;
  final bool railLeft;
  final bool masterLeft;
  final MeterBarPlace meters;

  /// Keys at the end of the toolbar and at the foot of the sidebar.
  final List<BarItem> toolbar, sidebar;

  /// Whether those keys were placed by hand.
  final bool barsChosen;

  /// Buttons in the sidebar, on every page.
  final List<CustomButton> buttons;

  /// Channels a musician does not see, for each mix. New ones show up.
  final Map<String, List<String>> unseen;

  /// The channel of the musician, for each mix. Empty for none of them.
  final Map<String, String> me;
  static const defaultToolbar = [
    BarItem.effects,
    BarItem.settings,
    BarItem.tools,
  ];
  static const defaultSidebar = [BarItem.solo];

  /// What the toolbar holds. Without a sidebar it takes those keys as well,
  /// once they were placed by hand. Until then it has Tools, with all of them.
  List<BarItem> bar({required bool rail}) => rail
      ? toolbar
      : barsChosen
      ? [...sidebar, ...toolbar]
      : const [BarItem.tools];

  const SurfaceLayout({
    this.width = 0,
    this.pins = const [],
    this.groups = true,
    this.filters = true,
    this.layersFirst = false,
    this.pageOrder = const [],
    this.sections = RailSection.values,
    this.railLeft = false,
    this.masterLeft = false,
    this.meters = MeterBarPlace.off,
    this.toolbar = defaultToolbar,
    this.sidebar = defaultSidebar,
    this.barsChosen = false,
    this.buttons = const [],
    this.unseen = const {},
    this.me = const {},
  });

  SurfaceLayout copyWith({
    int? width,
    List<String>? pins,
    bool? groups,
    bool? filters,
    List<String>? pageOrder,
    List<RailSection>? sections,
    bool? railLeft,
    bool? masterLeft,
    MeterBarPlace? meters,
    List<BarItem>? toolbar,
    List<BarItem>? sidebar,
    bool? barsChosen,
    List<CustomButton>? buttons,
    Map<String, List<String>>? unseen,
    Map<String, String>? me,
  }) => SurfaceLayout(
    width: width ?? this.width,
    pins: pins ?? this.pins,
    groups: groups ?? this.groups,
    filters: filters ?? this.filters,
    layersFirst: layersFirst,
    pageOrder: pageOrder ?? this.pageOrder,
    sections: sections ?? this.sections,
    railLeft: railLeft ?? this.railLeft,
    masterLeft: masterLeft ?? this.masterLeft,
    meters: meters ?? this.meters,
    toolbar: toolbar ?? this.toolbar,
    sidebar: sidebar ?? this.sidebar,
    barsChosen: barsChosen ?? this.barsChosen,
    buttons: buttons ?? this.buttons,
    unseen: unseen ?? this.unseen,
    me: me ?? this.me,
  );

  Map<String, Object> toJson() => {
    'width': width,
    'pins': pins,
    'groups': groups,
    'filters': filters,
    'layersFirst': layersFirst,
    'pageOrder': pageOrder,
    'sections': [for (final section in sections) section.name],
    'railLeft': railLeft,
    'masterLeft': masterLeft,
    if (meters != MeterBarPlace.off) 'meters': meters.name,
    'toolbar': [for (final item in toolbar) item.name],
    'sidebar': [for (final item in sidebar) item.name],
    'barsChosen': barsChosen,
    if (buttons.isNotEmpty)
      'buttons': [for (final button in buttons) button.toJson()],
    if (unseen.isNotEmpty) 'unseen': unseen,
    if (me.isNotEmpty) 'me': me,
  };

  factory SurfaceLayout.fromJson(Map data) {
    final order = data['pageOrder'], sections = data['sections'];
    // Each key once, and Tools always.
    final sidebar = data['sidebar'] is List
        ? BarItem._decode(data['sidebar']).toSet()
        : defaultSidebar.toSet();
    final toolbar =
        (data['toolbar'] is List
              ? BarItem._decode(data['toolbar']).toSet()
              : defaultToolbar.toSet())
          ..removeAll(sidebar);
    if (!sidebar.contains(BarItem.tools)) toolbar.add(BarItem.tools);
    return SurfaceLayout(
      width: cleanWidth(data['width']),
      pins: data['pins'] is List
          ? List.unmodifiable(<String>{
              for (final key in data['pins'] as List)
                if (key is String && key.isNotEmpty && key != 'main') key,
            })
          : const [],
      groups: data['groups'] != false,
      filters: data['filters'] != false,
      layersFirst: data['layersFirst'] == true,
      pageOrder: order is List
          ? List.unmodifiable(order.whereType<String>().toSet())
          : const [],
      sections: RailSection.order([
        if (sections is List)
          for (final name in sections)
            ?RailSection.values.where((s) => s.name == name).firstOrNull,
      ]),
      railLeft: data['railLeft'] == true,
      masterLeft: data['masterLeft'] == true,
      meters:
          MeterBarPlace.values
              .where((place) => place.name == data['meters'])
              .firstOrNull ??
          MeterBarPlace.off,
      toolbar: List.unmodifiable(toolbar),
      sidebar: List.unmodifiable(sidebar),
      barsChosen:
          data['barsChosen'] == true ||
          // Saved before this was noted down.
          data['barsChosen'] is! bool &&
              (!listEquals([...toolbar], defaultToolbar) ||
                  !listEquals([...sidebar], defaultSidebar)),
      buttons: CustomButton.decodeAll(data['buttons']),
      unseen: {
        if (data['unseen'] case final Map unseen)
          for (final MapEntry(:key, :value) in unseen.entries)
            if (key is String && value is List)
              key: List.unmodifiable(value.whereType<String>().toSet()),
      },
      me: {
        if (data['me'] case final Map me)
          for (final MapEntry(:key, :value) in me.entries)
            if (key is String && value is String) key: value,
      },
    );
  }

  @override
  bool operator ==(Object other) =>
      other is SurfaceLayout &&
      jsonEncode(other.toJson()) == jsonEncode(toJson());

  @override
  int get hashCode => jsonEncode(toJson()).hashCode;
}

class SavedSurface {
  final String name;
  final SurfaceLayout surface;
  final Map<StripKind, StripLayout> strips;
  const SavedSurface(this.name, this.surface, this.strips);

  SavedSurface named(String name) => SavedSurface(name, surface, strips);

  Map<String, Object?> toJson() => {
    'name': name,
    'surface': surface.toJson(),
    'strips': stripsToJson(strips),
  };

  static List<SavedSurface> decodeAll(Object? data) {
    final layouts = <SavedSurface>[];
    if (data is! List) return layouts;
    for (final item in data.whereType<Map>()) {
      final name = item['name'];
      final surface = item['surface'];
      if (name is! String || name.trim().isEmpty || surface is! Map) continue;
      // An earlier version saved one layout for every type of strip.
      final shared = item['strip'];
      final strip = shared is String ? StripLayout.tryDecode(shared) : null;
      layouts.add(
        SavedSurface(name, SurfaceLayout.fromJson(surface), {
          if (strip != null)
            for (final kind in StripKind.values) kind: strip,
          ...stripsFromJson(item['strips']),
        }),
      );
    }
    return layouts;
  }

  @override
  bool operator ==(Object other) =>
      other is SavedSurface &&
      jsonEncode(other.toJson()) == jsonEncode(toJson());

  @override
  int get hashCode => name.hashCode;
}

/// The rows of the strips under a name, to use on any page or type of strip.
class SavedStrips {
  final String name;

  /// Never empty.
  final Map<StripKind, StripLayout> strips;
  const SavedStrips(this.name, this.strips);

  /// A type it was not saved for looks like the first one that was.
  StripLayout layout(StripKind kind) => strips[kind] ?? strips.values.first;

  Map<String, Object?> toJson() => {
    'name': name,
    'strips': stripsToJson(strips),
  };

  static List<SavedStrips> decodeAll(Object? data) {
    final saved = <SavedStrips>[];
    if (data is! List) return saved;
    for (final item in data.whereType<Map>()) {
      final name = item['name'], strips = stripsFromJson(item['strips']);
      if (name is! String || name.trim().isEmpty || strips.isEmpty) continue;
      saved.add(SavedStrips(name, strips));
    }
    return saved;
  }
}
