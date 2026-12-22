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
      !channel.master && !channel.spacer && _open(channel);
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
    _mixer.midi.disarm();
    _active = true;
    _session = _sessionNow;
    if (key != null) _keys.add(key);
    _mixer.notifyListeners();
    notifyListeners();
  }

  void stop() {
    if (!_active) return;
    _active = false;
    _keys.clear();
    _last = null;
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
    if (!_keys.remove(channel.key)) _keys.add(channel.key);
    notifyListeners();
  }

  void chooseHere(bool on) {
    if (!_active || _progress != null) return;
    final here = _here.map((channel) => channel.key);
    on ? _keys.addAll(here) : _keys.removeAll(here.toList());
    notifyListeners();
  }

  void chooseNone() {
    if (!_active || _progress != null) return;
    _keys.clear();
    notifyListeners();
  }

  // --- undo -----------------------------------------------------------------
  /// [mix] is set for what belongs to the mix on the faders.
  ({List<_Changed> changes, Object? mix})? _last;

  /// Why the last change cannot be undone here, or null.
  String? get undoReason => _last == null
      ? 'Nothing to undo'
      : _last!.mix != null && _last!.mix != _store.mixerFaderDestination
      ? 'Go back to the mix it was made in'
      : null;
  bool get canUndo => undoReason == null && _progress == null;

  /// Puts every channel back that still is as the change left it.
  Future<String?> undo() async {
    if (!canUndo) return null;
    final changes = _last!.changes;
    _last = null;
    return _each(changes, (change) async {
      final failed = await change.undo?.call();
      return (name: change.name, undo: null, failed: failed != null);
    });
  }

  /// Goes through [items] one after the other and says which did not change.
  Future<String?> _each<T>(
    Iterable<T> items,
    Future<({String name, Future<String?> Function()? undo, bool failed})>
    Function(T item)
    change, {
    bool keep = false,
  }) async {
    final all = items.toList();
    final done = <_Changed>[];
    final failed = <String>[];
    for (final (index, item) in all.indexed) {
      if (!_active || _session != _sessionNow) return 'The mixer changed.';
      _progress = (done: index, all: all.length);
      notifyListeners();
      final result = await change(item);
      if (result.failed) failed.add(result.name);
      if (result.undo != null) done.add((name: result.name, undo: result.undo));
    }
    if (!_active) return null;
    _progress = null;
    if (keep && done.isNotEmpty) _last = (changes: done, mix: null);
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

  Future<String?> setGroup(String id, bool member) {
    if (_progress != null) return Future.value();
    return _each(keep: true, channels, (channel) async {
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
      : channels.any((c) => !_store.surfaceMuteOffered(c.channel!))
      ? 'No send mute on this mixer'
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
          if (note.value != muted || _mixer.muteLocked(channel)) {
            return 'Changed since';
          }
          _store.setMute(ch, !muted);
          return note.value == muted ? 'Not possible now' : null;
        },
      ));
    }
    if (done.isNotEmpty) {
      _last = (changes: done, mix: _store.mixerFaderDestination);
    }
    notifyListeners();
    return _failed(failed);
  }

  // --- level ----------------------------------------------------------------
  static double get _top => posToDb(1);

  /// Moves the levels of the mix on the faders by [db] and keeps what is
  /// between them. Steps with the same [step] are one change to undo.
  String? moveLevels(double db, {required Object step}) {
    if (_progress != null) return null;
    final moves = <({MixerChannel channel, double before, double after})>[];
    final failed = <String>[];
    for (final channel in channels) {
      final before = posToDb(_store.mixerFaderOf(channel.channel!).value);
      if (!before.isFinite) continue;
      if (!_store.canEditMixerFader(channel.channel!)) {
        failed.add(channel.name);
        continue;
      }
      // Not one can go further, or the balance between them would be lost.
      if (before + db > _top + .05) return '${channel.name} is at the top.';
      moves.add((channel: channel, before: before, after: before + db));
    }
    final mix = _store.mixerFaderDestination;
    if (_levels?.step != step || _levels?.mix != mix) {
      _levels = (step: step, mix: mix, moved: {});
    }
    final moved = _levels!.moved;
    for (final (:channel, :before, :after) in moves) {
      final note = _store.mixerFaderOf(channel.channel!);
      final from = note.value;
      _mixer._setQuietly(channel, after);
      if (note.value == from) {
        failed.add(channel.name);
        continue;
      }
      final first = moved[channel.key];
      moved[channel.key] = (
        channel: channel,
        // Someone else moved it between two steps.
        before: first == null || !_near(first.set, from)
            ? before
            : first.before,
        set: note.value,
      );
    }
    if (moved.isNotEmpty) {
      _last = (
        mix: mix,
        changes: [
          for (final (:channel, :before, :set) in moved.values)
            (
              name: channel.name,
              undo: () async {
                final note = _store.mixerFaderOf(channel.channel!);
                if (!_near(note.value, set)) return 'Changed since';
                _mixer._setQuietly(channel, before);
                return null;
              },
            ),
        ],
      );
    }
    notifyListeners();
    return _failed(failed);
  }

  ({
    Object step,
    Object? mix,
    Map<String, ({MixerChannel channel, double before, double set})> moved,
  })?
  _levels;

  /// The mixer rounds a level to its own steps.
  static bool _near(double a, double b) => (a - b).abs() <= .01;

  bool get hasLevels => channels.any(
    (c) => posToDb(_store.mixerFaderOf(c.channel!).value).isFinite,
  );
}
