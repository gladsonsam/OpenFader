part of 'controller.dart';

enum EditTab {
  strips('Strips'),
  channels('Channels'),
  pages('Pages'),
  sidebar('Sidebar');

  final String label;
  const EditTab(this.label);
}

/// The change that led to [setup] was made on page [from] and left [page] open.
typedef _EditState = ({MixerSetup setup, String from, String page});

/// Edit mode of the mixer. Every change makes a new [MixerSetup]; undo and
/// redo walk the list of them. Nothing here is sent to the mixer, and nothing
/// is saved before [done].
class LayoutEdit {
  LayoutEdit._(this._mixer);
  final MixerController _mixer;

  /// Kept after Done, so an earlier edit can still be undone.
  List<_EditState> _states = const [];
  int _at = 0;
  String? _scope;
  bool _active = false;
  Object? _merge;
  static const _limit = 200;

  ({List<_EditState> states, int at, String page})? _start;
  EditTab? tab;

  /// Strip changes go to the open page only, or to every page.
  bool pageOnly = true;

  /// The type of strip being changed. Null changes all of them.
  StripKind? kind;

  bool get active => _active;
  bool get canUndo => _active && _at > 0;
  bool get canRedo => _active && _at + 1 < _states.length;
  MixerSetup? get _draft => _active ? _states[_at].setup : null;

  MixerSetup get _setup => _states[_at].setup;
  MixerLayer get page => _mixer.activeLayer;

  /// Without a tab a narrow window starts with only the strips.
  void begin([EditTab? open]) {
    if (_active || _mixer._disposed) return;
    _mixer.endSpill();
    _mixer.midi.disarm();
    final prefs = PrefsService.instance;
    final scope = _mixer.mixerScope;
    if (_states.isEmpty ||
        _scope != scope ||
        _states[_at].setup.encode() != prefs.setupText) {
      final page = _mixer.selectionKey;
      _states = [(setup: prefs.setup, from: page, page: page)];
      _at = 0;
    }
    _scope = scope;
    _start = (states: _states, at: _at, page: _mixer.selectionKey);
    tab = open;
    _merge = null;
    _active = true;
    _mixer._layersChanged();
  }

  void open(EditTab? next) {
    tab = next;
    _mixer._editChanged();
  }

  void target({bool? pageOnly, required StripKind? kind}) {
    this.pageOnly = pageOnly ?? this.pageOnly;
    this.kind = kind;
    _mixer._editChanged();
  }

  Future<void> done() async {
    if (!_active) return;
    final start = _start!;
    if (!identical(_setup, start.states[start.at].setup)) {
      await PrefsService.instance.saveSetup(_setup);
    }
    _active = false;
    _start = null;
    _mixer._layersChanged();
  }

  void cancel() {
    final start = _start;
    if (!_active || start == null) return;
    _states = start.states;
    _at = start.at;
    _start = null;
    _active = false;
    _show(start.page);
    _mixer._layersChanged();
  }

  void _clear() {
    _states = const [];
    _at = 0;
    _start = null;
    _active = false;
  }

  /// Another mixer has its own pages. Leave the edit instead of applying it.
  void _checkMixer() {
    if (_scope != null && _scope != _mixer.mixerScope) {
      _clear();
      _scope = null;
    }
  }

  /// Changes with the same [merge] in a row are one step, such as one drag.
  void _apply(MixerSetup next, {Object? merge, String? page}) {
    if (!_active) return;
    final from = _mixer.selectionKey;
    final state = (setup: next, from: from, page: page ?? from);
    final joined = merge != null && merge == _merge && _at > 0;
    _merge = merge;
    final states = [..._states.take(joined ? _at : _at + 1), state];
    if (states.length > _limit) states.removeAt(0);
    _states = states;
    _at = states.length - 1;
    if (page != null) _show(page);
    _mixer._layersChanged();
  }

  /// Ends a drag, so the next one is its own step.
  void endStep() => _merge = null;

  void undo() {
    if (!canUndo) return;
    final page = _states[_at].from;
    _at--;
    _merge = null;
    _show(page);
    _mixer._layersChanged();
  }

  void redo() {
    if (!canRedo) return;
    _at++;
    _merge = null;
    _show(_states[_at].page);
    _mixer._layersChanged();
  }

  void _show(String key) {
    final keys = [for (final page in _mixer.pages) page.key];
    final next = keys.contains(key)
        ? key
        : _states.isNotEmpty && keys.contains(_states[_at].page)
        ? _states[_at].page
        : keys.firstOrNull;
    if (next != null) unawaited(_mixer.openPage(next));
  }

  // --- strips ---------------------------------------------------------------

  Iterable<StripKind> get _kinds => kind == null ? StripKind.values : [kind!];

  /// The layout shown in the panel for the chosen type of strip.
  StripLayout get layout => _mixer.stripLayout(_kinds.first);

  /// Whether the chosen types do not all look the same now.
  bool get mixed => _kinds.any((kind) => _mixer.stripLayout(kind) != layout);

  void strips(StripLayout Function(StripLayout) change, {Object? merge}) {
    final changed = {
      for (final kind in _kinds) kind: change(_mixer.stripLayout(kind)),
    };
    final page = this.page;
    if (pageOnly) {
      _putPage(
        page.copyWith(strips: {...page.strips, ...changed}),
        merge: merge,
      );
      return;
    }
    _putPage(
      page.copyWith(
        strips: {...page.strips}
          ..removeWhere((kind, _) => changed.containsKey(kind)),
      ),
      from: _setup.copyWith(strips: {..._setup.strips, ...changed}),
      merge: merge,
    );
  }

  /// Give every page the strips of this one.
  void useEverywhere() {
    final strips = {
      for (final kind in StripKind.values) kind: _mixer.stripLayout(kind),
    };
    _apply(
      _setup.copyWith(
        strips: strips,
        pages: [
          for (final page in _setup.pages) page.copyWith(strips: const {}),
        ],
      ),
    );
  }

  void clearPageStrips() => _putPage(page.copyWith(strips: const {}, width: 0));

  /// Width in points. 0 is automatic.
  void setWidth(int width, {Object? merge}) {
    if (pageOnly) {
      _putPage(page.copyWith(width: width), merge: merge);
    } else {
      final scope = _mixer.mixerScope;
      _putPage(
        page.copyWith(width: 0),
        from: _setup.withSurface(scope, _mixer.surface.copyWith(width: width)),
        merge: merge,
      );
    }
  }

  void automaticSizes() {
    setWidth(0, merge: 'sizes');
    strips(
      (layout) => layout.copyWith(
        sizes: const {},
        faderWeight: StripLayout.defaultFaderWeight,
      ),
      merge: 'sizes',
    );
    endStep();
  }

  /// Why this mixer cannot show [row] on the chosen strips.
  String? unavailable(StripElement row) {
    final reasons = [for (final kind in _kinds) _rowReason(row, kind)];
    return reasons.contains(null) ? null : reasons.first;
  }

  String? previewUnavailable(StripPreview part) {
    final reasons = [for (final kind in _kinds) _previewReason(part, kind)];
    return reasons.contains(null) ? null : reasons.first;
  }

  Iterable<int> _channelsOf(StripKind kind) {
    if (kind == StripKind.main) return [?_mixer.masterIdentityChannel];
    return [
      for (final strip in _mixer.store.engine.strips)
        if (strip.key != 'main' &&
            strip.key != _mixer.store.masterProcessingTarget &&
            _mixer.store.engine.hasConnector(strip.ch) &&
            _mixer._kindOf(strip.ch) == kind)
          strip.ch,
    ];
  }

  String? _reason(StripKind kind, bool Function(int) offers) {
    if (!_mixer.store.engine.capsReady) return null;
    final channels = _channelsOf(kind);
    if (kind != StripKind.main && channels.isEmpty) {
      return 'This mixer has no ${kind.label.toLowerCase()}';
    }
    return channels.any(offers)
        ? null
        : 'This mixer has none on ${kind == StripKind.main ? 'the main strip' : kind.label.toLowerCase()}';
  }

  String? _rowReason(StripElement row, StripKind kind) {
    final store = _mixer.store;
    return switch (row) {
      StripElement.processing =>
        StripPreview.values.every((part) => _previewReason(part, kind) != null)
            ? _reason(kind, (_) => false)
            : null,
      // The main strip has the mix picker in this row.
      StripElement.pan when kind == StripKind.main =>
        store.busRows.length > 1 ? null : 'This mixer has one mix',
      StripElement.pan => _reason(kind, (ch) => store.stripOffers(ch, 'pan')),
      StripElement.solo when kind == StripKind.main =>
        store.showMasterSolo ? null : 'This mix has no solo',
      StripElement.solo => _reason(kind, (ch) => store.stripOffers(ch, 'solo')),
      StripElement.mute when kind != StripKind.main => _reason(
        kind,
        (ch) => store.stripOffers(ch, 'mute'),
      ),
      _ => null,
    };
  }

  String? _previewReason(StripPreview part, StripKind kind) {
    final store = _mixer.store;
    bool processor(int ch, ChannelTab tab) => kind == StripKind.main
        ? _mixer.hasProcessor(_mixer.master, tab)
        : store.stripHasProcessor(ch, tab);
    return _reason(
      kind,
      (ch) => switch (part) {
        StripPreview.gain => store.stripOffers(ch, 'gain'),
        StripPreview.eq => processor(ch, ChannelTab.eq),
        StripPreview.dynamics =>
          processor(ch, ChannelTab.gate) || processor(ch, ChannelTab.comp),
      },
    );
  }

  // --- pages ----------------------------------------------------------------

  void _putPage(MixerLayer next, {MixerSetup? from, Object? merge}) {
    final setup = from ?? _setup;
    // A built-in page without changes needs no entry.
    final plain =
        next.builtIn &&
        next.followsBank &&
        next.width == 0 &&
        next.strips.isEmpty &&
        !_renamed(next);
    _apply(
      plain ? setup.withoutPage(next) : setup.withPage(next),
      merge: merge,
    );
  }

  bool _renamed(MixerLayer page) => _mixer.store.banks.any(
    (bank) => bank.key == page.id && bank.label != page.name,
  );

  /// Whether a built-in page differs from the one that comes with the mixer.
  bool get canRestore =>
      page.builtIn && _setup.builtIn(_mixer.mixerScope, page.id) != null;
  void restorePage() => _apply(_setup.withoutPage(page));

  /// Channels of the page, including ones the mixer does not show now.
  List<String> get pageKeys =>
      page.followsBank ? _mixer.store.bankKeys(page.id) : page.channelKeys;

  void _putKeys(List<String> keys) => _putPage(
    page.copyWith(channelKeys: List.unmodifiable(keys), followsBank: false),
  );

  List<String> _withPeer(String key) {
    final strips = _mixer.store.engine.strips;
    final strip = strips.where((s) => s.key == key).firstOrNull;
    final pair = strip == null ? null : _mixer._linkedPair(strip.ch);
    if (pair == null) return [key];
    return [
      for (final ch in pair)
        for (final strip in strips)
          if (strip.ch == ch) strip.key,
    ];
  }

  void showChannel(String key, bool on) {
    final group = _withPeer(key);
    final keys = [...pageKeys]..removeWhere(group.contains);
    _putKeys(on ? [...keys, ...group] : keys);
  }

  void showAllChannels(bool on) => _putKeys(
    on
        ? {
            ...pageKeys,
            for (final row in _mixer.layerChannels) row.key,
          }.toList()
        : const [],
  );

  /// Move a channel among the ones on screen. Linked channels move together,
  /// and channels this mixer does not show keep their place.
  void moveChannel(List<String> visible, int from, int to) {
    if (from < 0 || from >= visible.length) return;
    final order = [...visible];
    order.insert(to.clamp(0, order.length - 1), order.removeAt(from));
    if (listEquals(order, visible)) return;
    final keys = pageKeys;
    final groups = <List<String>>[];
    final seen = <String>{};
    for (final key in keys) {
      if (seen.contains(key)) continue;
      final group = _withPeer(key).where(keys.contains).toList();
      seen.addAll(group);
      groups.add(group.isEmpty ? [key] : group);
    }
    final shown = {
      for (final key in visible)
        key: groups.where((group) => group.contains(key)).firstOrNull,
    };
    if (shown.containsValue(null)) return;
    var next = 0;
    _putKeys([
      for (final group in groups)
        ...shown.containsValue(group) ? shown[order[next++]]! : group,
    ]);
  }

  void renamePage(String name) => _putPage(page.copyWith(name: name));

  String _freeName(String name) {
    final names = {for (final entry in _mixer.pages) entry.page.name};
    var free = name;
    for (var n = 2; names.contains(free); n++) {
      free = '$name $n';
    }
    return free;
  }

  void _addPage(MixerLayer page) => _apply(
    _setup.withPage(page),
    page: '${MixerController._layerSelectionPrefix}${page.id}',
  );

  void addPage([MixerLayerTemplate? template]) {
    final keys =
        template?.resolve(_mixer.layerChannels).channelKeys ?? const <String>[];
    tab = EditTab.channels;
    _addPage(
      MixerLayer(
        id: MixerLayer.newId(),
        name: _freeName(template?.name ?? 'Page ${_ownPages.length + 1}'),
        channelKeys: keys,
        scope: _mixer.mixerScope,
      ),
    );
  }

  void copyPage() => _addPage(
    MixerLayer(
      id: MixerLayer.newId(),
      name: _freeName('${page.name} copy'),
      channelKeys: List.unmodifiable(pageKeys),
      stripsPerPage: page.stripsPerPage,
      scope: _mixer.mixerScope,
      width: page.width,
      strips: page.strips,
      arrangements: page.arrangements,
    ),
  );

  List<MixerLayer> get _ownPages => _setup.pagesFor(_mixer.mixerScope).toList();

  void deletePage() {
    if (!page.builtIn) _apply(_setup.withoutPage(page), page: 'view:all');
  }

  void movePage(int delta) {
    final own = _ownPages;
    final index = own.indexWhere((other) => other == page);
    final other = index < 0 ? null : own.elementAtOrNull(index + delta);
    if (other == null || index + delta < 0) return;
    final pages = [..._setup.pages];
    final a = pages.indexOf(page), b = pages.indexOf(other);
    pages[a] = other;
    pages[b] = page;
    _apply(_setup.copyWith(pages: pages));
  }

  bool canMovePage(int delta) {
    final index = _ownPages.indexWhere((other) => other == page);
    return index >= 0 && index + delta >= 0 && index + delta < _ownPages.length;
  }

  /// Show an own page on every mixer, or on this one only.
  void shareWithMixers(bool all) {
    final current = page;
    if (current.builtIn) return;
    final pages = [..._setup.pages];
    pages[pages.indexOf(current)] = all
        ? current.copyWith(clearScope: true)
        : current.copyWith(scope: _mixer.mixerScope);
    _apply(_setup.copyWith(pages: pages));
  }

  void arrange(MusicianLayout? controls) {
    final endpoint = _mixer.layerEndpoint;
    if (endpoint == null || page.builtIn) return;
    _putPage(page.withArrangement(endpoint, controls));
  }

  /// Text with every own page, for another device.
  String get sharedPages => MixerLayer.encodeList([
    for (final page in _ownPages) page.shared(_mixer.layerEndpoint),
  ]);

  /// Add shared pages. Nothing here is replaced: a page that differs from the
  /// one with its ID or name becomes another page.
  int importPages(List<MixerLayer> incoming) {
    final pages = [..._setup.pages];
    for (final (index, page) in incoming.indexed) {
      if (page.builtIn || pages.any((p) => !p.builtIn && p.sameAs(page))) {
        continue;
      }
      var name = page.name;
      for (var n = 2; pages.any((p) => p.name == name); n++) {
        name = '${page.name} $n';
      }
      pages.add(
        page.copyWith(
          id: pages.any((p) => p.id == page.id)
              ? '${MixerLayer.newId()}_$index'
              : page.id,
          name: name,
          clearScope: true,
        ),
      );
    }
    final added = pages.length - _setup.pages.length;
    if (added > 0) _apply(_setup.copyWith(pages: pages));
    return added;
  }

  // --- this mixer -------------------------------------------------------------

  void surface(SurfaceLayout next) =>
      _apply(_setup.withSurface(_mixer.mixerScope, next));

  List<SavedSurface> get savedLayouts => _setup.savedFor(_mixer.mixerScope);

  void saveLayout(String name) => _apply(
    _setup.withSaved(_mixer.mixerScope, [
      ...savedLayouts,
      SavedSurface(name, _mixer.surface, {
        for (final kind in StripKind.values) kind: _setup.strip(kind),
      }),
    ]),
  );

  void useLayout(SavedSurface layout) => _apply(
    _setup
        .withSurface(_mixer.mixerScope, layout.surface)
        .copyWith(strips: {..._setup.strips, ...layout.strips}),
  );

  void deleteLayout(SavedSurface layout) => _apply(
    _setup.withSaved(_mixer.mixerScope, [...savedLayouts]..remove(layout)),
  );
}
