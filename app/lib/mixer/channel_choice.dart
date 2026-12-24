part of 'controller.dart';

/// What a change did to one channel. [undo] is null where nothing changed.
typedef _Changed = ({String name, Future<String?> Function()? undo});

/// A group that chosen channels can be put in, and how many of them are in it.
typedef ChosenGroup = ({String id, String label, int inIt});

/// Several channels chosen on their strips, to change all of them at once.
/// Every write goes the same checked way as on a single channel. Preamp gain
/// and phantom power are left out on purpose.
class ChannelChoice extends ChangeNotifier {
  ChannelChoice._(this._mixer);
  final MixerController _mixer;
  AppStore get _store => _mixer.store;

  bool _active = false;
  Object? _session;
  final _keys = <String>{};

  bool get active => _active;

  /// Only channels that are on the mixer and open to this device.
  List<MixerChannel> get channels => [
    for (final channel in _mixer.stripsOf(_keys))
      if (_open(channel)) channel,
  ];
  int get count => channels.length;
  bool has(String key) => _keys.contains(key);

  bool canChoose(MixerChannel channel) =>
      !channel.master &&
      !channel.spacer &&
      _open(channel) &&
      (_asked == null || _asked!.from.contains(channel.key));
  bool _open(MixerChannel channel) =>
      channel.channel != null && channel.unavailable == null;

  List<MixerChannel> get _here => {
    for (final channel in [
      ..._mixer.placed,
      ..._mixer.pinnedChannels(_mixer.surface.pins),
    ])
      if (canChoose(channel)) channel.key: channel,
  }.values.toList();
  bool get allHere =>
      _here.isNotEmpty && _here.every((channel) => has(channel.key));

  /// How far a change is that goes through the channels one by one.
  ({int done, int all})? get progress => _progress;
  ({int done, int all})? _progress;

  void start([String? key]) {
    if (_active || _mixer.edit.active || !_mixer.connected) return;
    _mixer.endSpill();
    _mixer.midi.release();
    _active = true;
    _session = _sessionNow;
    if (key != null) _keys.add(key);
    _mixer.notifyListeners();
    notifyListeners();
  }

  // --- for someone else -----------------------------------------------------
  /// Set while channels are chosen for another device. Nothing is changed on
  /// the mixer then.
  ({Set<String> from, Completer<Set<String>?> answer})? _asked;
  bool get asked => _asked != null;

  /// Lets [from] be chosen on their strips, starting with [chosen]. Null when
  /// it was left without an answer.
  Future<Set<String>?> ask({
    required Set<String> from,
    required Set<String> chosen,
  }) {
    stop();
    final answer = Completer<Set<String>?>();
    _asked = (from: {...from}, answer: answer);
    start();
    if (!_active) {
      _asked = null;
      return Future.value();
    }
    _keys.addAll(chosen.intersection(from));
    notifyListeners();
    return answer.future;
  }

  bool get allAsked => _asked?.from.every(_keys.contains) ?? false;
  void chooseAsked(bool all) {
    final from = _asked?.from;
    if (from == null) return;
    _keys.clear();
    if (all) _keys.addAll(from);
    notifyListeners();
  }

  void giveAnswer() {
    final asked = _asked;
    if (asked == null || _keys.isEmpty) return;
    _asked = null;
    final chosen = {..._keys};
    stop();
    asked.answer.complete(chosen);
  }

  /// Both sides of a linked pair are shown to the other device or neither.
  Set<String> _sides(MixerChannel channel) {
    final asked = _asked, pair = _mixer._linkedPair(channel.channel!);
    return {
      channel.key,
      if (asked != null && pair != null)
        for (final strip in _store.engine.strips)
          if (pair.contains(strip.ch) && asked.from.contains(strip.key))
            strip.key,
    };
  }

  void stop() {
    final asked = _asked;
    _asked = null;
    asked?.answer.complete(null);
    if (!_active) return;
    closeSettings();
    _active = false;
    _keys.clear();
    _done.clear();
    _levels = null;
    _progress = null;
    _mixer.notifyListeners();
    notifyListeners();
  }

  Object get _sessionNow => (_store.engine.driver, _store.connectionEpoch);
  void _checkMixer() {
    if (_active && (_session != _sessionNow || !_mixer.connected)) stop();
  }

  void toggle(MixerChannel channel) {
    if (!_active || _progress != null || !canChoose(channel)) return;
    final sides = _sides(channel);
    _keys.contains(channel.key) ? _keys.removeAll(sides) : _keys.addAll(sides);
    _levels = null;
    notifyListeners();
  }

  void chooseHere(bool on) {
    if (!_active || _progress != null) return;
    final here = _here.expand(_sides).toList();
    on ? _keys.addAll(here) : _keys.removeAll(here);
    _levels = null;
    notifyListeners();
  }

  void chooseNone() {
    if (!_active || _progress != null) return;
    _keys.clear();
    _levels = null;
    notifyListeners();
  }

  // --- undo -----------------------------------------------------------------
  /// What was changed since the start, the last one at the end. [mix] is set
  /// for what belongs to the mix on the faders.
  /// With a [press] all of it is one change for Undo in Tools as well.
  final _done = <({List<_Changed> changes, Object? mix, Object? press})>[];

  /// Why the last of them cannot be undone here, or null.
  String? get undoReason => _done.isEmpty
      ? 'Nothing to undo'
      : _done.last.mix != null && _done.last.mix != _store.mixerFaderDestination
      ? 'Go back to the mix it was made in'
      : null;
  bool get canUndo => undoReason == null && _progress == null;

  /// Puts every channel back that still is as the change left it.
  Future<String?> undo() async {
    if (!canUndo) return null;
    final (:changes, mix: _, :press) = _done.removeLast();
    _levels = null;
    final result = await _each(changes, press: press, (change) async {
      final failed = await change.undo?.call();
      return (name: change.name, undo: null, failed: failed != null);
    });
    unawaited(_shareNext());
    return result;
  }

  /// Goes through [items] one after the other and says which did not change.
  Future<String?> _each<T>(
    Iterable<T> items,
    Future<({String name, Future<String?> Function()? undo, bool failed})>
    Function(T item)
    change, {
    bool keep = false,
    Object? press,
  }) async {
    final all = items.toList();
    final done = <_Changed>[];
    final failed = <String>[];
    for (final (index, item) in all.indexed) {
      if (!_active || _session != _sessionNow) return 'The mixer changed.';
      _progress = (done: index, all: all.length);
      notifyListeners();
      final result = await (press == null
          ? change(item)
          : _store.asOneChange(press, () => change(item), once: true));
      if (result.failed) failed.add(result.name);
      if (result.undo != null) done.add((name: result.name, undo: result.undo));
    }
    if (!_active) return null;
    _progress = null;
    if (keep && done.isNotEmpty) {
      _done.add((changes: done, mix: null, press: press));
      _levels = null;
    }
    notifyListeners();
    return _failed(failed);
  }

  static String? _failed(List<String> names) => switch (names) {
    [] => null,
    [final name] => '$name did not change.',
    [final name, ...final more] =>
      '$name and ${more.length} more did not change.',
  };

  // --- color ----------------------------------------------------------------
  /// Both channels of a strip that stands for a linked pair.
  List<ChannelNameTarget> _targets(MixerChannel channel) => [
    for (final ch in _mixer._linkedPair(channel.channel!) ?? [channel.channel!])
      ?_store.captureNameTarget(ch),
  ];

  /// The colors that every chosen channel can have.
  List<ChannelColorChoice> get colors {
    List<ChannelColorChoice>? common;
    for (final channel in channels) {
      for (final target in _targets(channel)) {
        final choices = _store.colorsForChannel(target);
        common = common == null
            ? choices
            : common
                  .where(
                    (color) => choices.any(
                      (other) =>
                          other.value == color.value &&
                          other.label == color.label,
                    ),
                  )
                  .toList();
      }
    }
    return common ?? const [];
  }

  /// The color all of them have now.
  double? get color {
    final now = {
      for (final channel in channels)
        for (final target in _targets(channel)) _store.colorForChannel(target),
    };
    return now.length == 1 ? now.single : null;
  }

  Future<String?> setColor(double value) {
    if (_progress != null) return Future.value();
    return _each(
      keep: true,
      press: Object(),
      [
        for (final channel in channels)
          for (final target in _targets(channel))
            (name: channel.name, target: target),
      ],
      (item) async {
        final before = _store.colorForChannel(item.target);
        if (before == value) {
          return (name: item.name, undo: null, failed: false);
        }
        final error = await _store.colorChannel(item.target, value);
        Future<String?> back() async {
          final now = _store.captureNameTarget(item.target.channel);
          if (now != null && _store.colorForChannel(now) == before) return null;
          if (now == null || _store.colorForChannel(now) != value) {
            return 'Changed since';
          }
          return _store.colorChannel(now, before!);
        }

        return (
          name: item.name,
          failed: error != null,
          undo: error != null || before == null ? null : back,
        );
      },
    );
  }

  // --- groups ---------------------------------------------------------------
  static final _group = RegExp(r'^(mute_group:|dca)');

  /// The groups that every chosen channel can be in.
  List<ChosenGroup> get groups {
    final targets = [
      for (final channel in channels)
        ?_store.captureNameTarget(channel.channel),
    ];
    if (targets.isEmpty) return const [];
    final offered = [
      for (final target in targets)
        {
          for (final group in _store.assignmentsForChannel(target))
            if (_group.hasMatch(group.id))
              group.id:
                  group.id.startsWith('mute_group:') &&
                      int.tryParse(group.label) != null
                  ? 'Mute group ${group.label}'
                  : group.label,
        },
    ];
    return [
      for (final MapEntry(key: id, value: label) in offered.first.entries)
        if (offered.every((groups) => groups.containsKey(id)))
          (
            id: id,
            label: label,
            inIt: targets
                .where((t) => _store.assignmentForChannel(t, id) == true)
                .length,
          ),
    ];
  }

  /// One fader for all of them, as a new piece of the open page. Null where
  /// the page is not built from pieces.
  PagePiece? get newGroup {
    final layout = _mixer.pageLayout, chosen = channels;
    if (layout == null ||
        !_mixer.canEditLayout ||
        chosen.length < 2 ||
        chosen.length > PageLayout.maxActions) {
      return null;
    }
    const kind = PieceKind.group;
    final piece = PagePiece(
      control: kind,
      members: List.unmodifiable([for (final channel in chosen) channel.key]),
      x: 0,
      y: 0,
      width: kind.normal.$1,
      height: kind.normal.$2,
    );
    return layout.free(piece) == null ? null : piece;
  }

  /// Opens the layout editor with the new group fader on the page.
  void makeGroup() {
    final piece = newGroup;
    if (_progress == null && piece != null) _mixer.edit.beginWithPiece(piece);
  }

  Future<String?> setGroup(String id, bool member) {
    if (_progress != null) return Future.value();
    return _each(keep: true, press: Object(), channels, (channel) async {
      Future<String?> assign(bool value) async {
        final target = _store.captureNameTarget(channel.channel);
        return target == null
            ? 'Not on this mixer'
            : (await _store.assignChannel(
                target,
                id,
                value,
                expected: !value,
              )).error;
      }

      final target = _store.captureNameTarget(channel.channel);
      if (target != null && _store.assignmentForChannel(target, id) == member) {
        return (name: channel.name, undo: null, failed: false);
      }
      final error = await assign(member);
      return (
        name: channel.name,
        failed: error != null,
        undo: error != null ? null : () => assign(!member),
      );
    });
  }

  // --- mute -----------------------------------------------------------------
  /// Why the mutes cannot be used, or null.
  String? get muteReason => channels.isEmpty
      ? 'Choose channels first'
      : channels.any((c) => !_store.muteOpen(c.channel!))
      ? 'Mute is not open to you'
      : null;
  bool get allMuted {
    final chosen = channels;
    return chosen.isNotEmpty &&
        chosen.every((c) => _store.muteOf(c.channel!).value);
  }

  /// Leaves out channels with a locked mute.
  String? setMuted(bool muted) {
    if (_progress != null || muteReason != null) return null;
    final failed = <String>[], done = <_Changed>[];
    for (final channel in channels) {
      final ch = channel.channel!;
      final note = _store.muteOf(ch);
      if (note.value == muted) continue;
      if (!_mixer.muteLocked(channel)) _store.setMute(ch, muted);
      if (note.value != muted) {
        failed.add(channel.name);
        continue;
      }
      done.add((
        name: channel.name,
        undo: () async {
          // Someone else already did.
          if (note.value != muted) return null;
          if (_mixer.muteLocked(channel)) {
            return 'Changed since';
          }
          _store.setMute(ch, !muted);
          return note.value == muted ? 'Not possible now' : null;
        },
      ));
    }
    if (done.isNotEmpty) {
      _levels = null;
      _done.add((
        changes: done,
        mix: _store.mixerFaderDestination,
        press: null,
      ));
    }
    notifyListeners();
    return _failed(failed);
  }

  // --- settings -------------------------------------------------------------
  /// Whether a channel page is open that changes all chosen channels.
  bool get settingsOpen => _settingsOpen;
  bool _settingsOpen = false;
  final _settled = <SettledSetting>[];
  bool _sharing = false;

  /// What went wrong with the last shared setting, for a notice.
  final problem = ValueNotifier<String?>(null);

  /// The chosen channels that have more than a fader.
  List<MixerChannel> get settingsChannels => [
    for (final channel in channels)
      if (_hasSettings(channel.channel!)) channel,
  ];
  bool _hasSettings(int ch) =>
      _store.stripHasProcessor(ch, ChannelTab.eq) ||
      _store.stripHasProcessor(ch, ChannelTab.gate) ||
      _store.stripHasProcessor(ch, ChannelTab.comp) ||
      _store.stripOffers(ch, 'gain') ||
      _store.stripHasSource(ch) ||
      _store.stripSends.any((send) => _store.stripHasSend(ch, send.key));

  List<int> _membersOf(MixerChannel channel) =>
      _mixer._linkedPair(channel.channel!) ?? [channel.channel!];

  /// The chosen channel whose page is open.
  MixerChannel? get settingsChannel => !_settingsOpen
      ? null
      : settingsChannels
            .where((c) => _membersOf(c).contains(_store.channelIndex))
            .firstOrNull;

  /// Opens the page of one of them. What is changed there goes to all.
  void openSettings() {
    final chosen = settingsChannels;
    if (chosen.isEmpty) return;
    _settingsOpen = true;
    _store.shareSettings([
      for (final channel in chosen) ..._membersOf(channel),
    ], _settle);
    _mixer.select(chosen.where((c) => c.selected).firstOrNull ?? chosen.first);
    notifyListeners();
  }

  void closeSettings() {
    if (!_settingsOpen) return;
    _settingsOpen = false;
    _store.shareSettings(const [], null);
    _settled.clear();
    notifyListeners();
  }

  /// To the page of the next chosen channel.
  void stepSettings(int delta) {
    final chosen = settingsChannels;
    final at = chosen.indexWhere(
      (c) => _membersOf(c).contains(_store.channelIndex),
    );
    final next = at + delta.sign;
    if (at < 0 || next < 0 || next >= chosen.length) return;
    _mixer.select(chosen[next]);
    notifyListeners();
  }

  void _settle(SettledSetting setting) {
    _settled.add(setting);
    unawaited(_shareNext());
  }

  Future<void> _shareNext() async {
    if (_sharing) return;
    _sharing = true;
    while (_settingsOpen && _progress == null && _settled.isNotEmpty) {
      final failed = await _share(_settled.removeAt(0));
      if (failed != null) {
        // The same words twice are two notices.
        problem
          ..value = null
          ..value = failed;
      }
    }
    _sharing = false;
  }

  /// The last shared setting and what its channels had before. Moving it again
  /// is the same change to undo.
  ({String field, List<_Changed> changes, Map<int, Object> before})? _shared;

  Future<String?> _share(SettledSetting setting) async {
    final (:channel, :field, :before, :value) = setting;
    final last = _shared;
    final again =
        last != null &&
        last.field == field &&
        _done.isNotEmpty &&
        identical(_done.last.changes, last.changes);
    final had = {...?(again ? last.before : null)};
    Future<String?> Function() back(int ch) => () async {
      final now = _store.settingOf(ch, field), old = had[ch]!;
      if (sameSetting(now, old)) return null;
      if (!sameSetting(now, value)) return 'Changed since';
      return (await _store.applySetting(ch, field, old)).error;
    };
    final done = _done.length;
    final result = await _each(keep: true, settingsChannels, (item) async {
      final ch = item.channel!;
      if (_membersOf(item).contains(channel)) {
        had.putIfAbsent(channel, () => before);
        return (name: item.name, undo: back(channel), failed: false);
      }
      final applied = await _store.applySetting(ch, field, value);
      if (applied.before case final before?) had.putIfAbsent(ch, () => before);
      return (
        name: item.name,
        undo: had.containsKey(ch) ? back(ch) : null,
        failed: applied.error != null,
      );
    });
    if (_done.length > done) {
      if (again) _done.removeAt(done - 1);
      _shared = (field: field, changes: _done.last.changes, before: had);
    }
    return result;
  }

  // --- level ----------------------------------------------------------------
  static double get _top => posToDb(1);

  /// The steps since the last other change. Each level is worked out from its
  /// [start] and the [total], so a channel that went all the way down comes
  /// back with the others. [back] is what undo returns to.
  ({
    Object? mix,
    double total,
    Map<String, ({MixerChannel channel, double start, double back, double set})>
    moved,
  })?
  _levels;
  double get movedLevels =>
      _levels?.mix == _store.mixerFaderDestination ? _levels?.total ?? 0 : 0;

  /// Moves the levels of the mix on the faders by [db] and keeps what is
  /// between them. Steps one after the other are one change to undo.
  String? moveLevels(double db) {
    if (_progress != null) return null;
    final mix = _store.mixerFaderDestination;
    if (_levels?.mix != mix) _levels = null;
    final before = _levels?.total ?? 0, total = before + db;
    final moved = {...?_levels?.moved};
    final failed = <String>[];
    final moves =
        <({MixerChannel channel, double start, double back, double now})>[];
    for (final channel in channels) {
      final now = _store.mixerFaderOf(channel.channel!).value;
      var known = moved[channel.key];
      // Someone else moved it between two steps. That is where it starts now.
      if (known != null && !_near(known.set, now)) known = null;
      final level = faderDb(now);
      if (known == null && !level.isFinite) {
        moved.remove(channel.key);
        continue;
      }
      final start = known?.start ?? level - before;
      // Not one can go further, or the balance between them would be lost.
      if (start + total > _top + .05) return '${channel.name} is at the top.';
      moves.add((
        channel: channel,
        start: start,
        back: known?.back ?? level,
        now: now,
      ));
    }
    if (db < 0 && moves.every((move) => move.now == 0)) {
      return moves.isEmpty ? null : 'All of them are down.';
    }
    var any = false;
    for (final (:channel, :start, :back, :now) in moves) {
      final note = _store.mixerFaderOf(channel.channel!);
      final may = _store.canEditMixerFader(channel.channel!);
      // Null is where it already is.
      final wanted = may
          ? _store.mixerEntryPosition(channel.channel, start + total) ?? now
          : now;
      if (wanted != now) _mixer._setQuietly(channel, start + total);
      final refused = !may || wanted != now && note.value == now;
      if (refused) failed.add(channel.name);
      any = any || !refused;
      if (refused && !moved.containsKey(channel.key)) continue;
      moved[channel.key] = (
        channel: channel,
        // One that stays behind goes on from where it is.
        start: refused && now > 0 ? faderDb(now) - total : start,
        back: back,
        set: note.value,
      );
    }
    if (any) {
      // Steps of one run are one change.
      if (_levels != null) _done.removeLast();
      _levels = (mix: mix, total: total, moved: moved);
      _done.add((
        press: null,
        mix: mix,
        changes: [
          for (final (:channel, :back, :set, start: _) in moved.values)
            (
              name: channel.name,
              undo: () async {
                final note = _store.mixerFaderOf(channel.channel!);
                final wanted = _store.mixerEntryPosition(channel.channel, back);
                if (wanted == null) return null;
                if (!_near(note.value, set)) return 'Changed since';
                _mixer._setQuietly(channel, back);
                return _near(note.value, wanted) ? null : 'Not possible now';
              },
            ),
        ],
      ));
    }
    notifyListeners();
    return _failed(failed);
  }

  /// The mixer rounds a level to its own steps.
  static bool _near(double a, double b) => (a - b).abs() <= .01;

  bool get hasLevels =>
      movedLevels != 0 ||
      channels.any(
        (c) => faderDb(_store.mixerFaderOf(c.channel!).value).isFinite,
      );
}
