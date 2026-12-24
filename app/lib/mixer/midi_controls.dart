part of 'controller.dart';

class MidiPort {
  final String? id;
  final String name;
  const MidiPort._(this.id, this.name);
  const MidiPort.virtual() : this._(null, 'Virtual port');

  static MidiPort? _decode(Object? data) => switch (data) {
    {'kind': 'virtual'} => const MidiPort.virtual(),
    {'kind': 'existing', 'id': final String id, 'name': final String name} =>
      MidiPort._(id, name),
    _ => null,
  };

  Map<String, Object?> toJson() => id == null
      ? {'kind': 'virtual'}
      : {'kind': 'existing', 'id': id, 'name': name};

  /// This one in [ports]. A device that was plugged in again can have another
  /// ID, but then its name has to be the only one.
  MidiPort? _among(List<MidiPort> ports) {
    if (ports.contains(this)) return this;
    final same = ports.where((port) => port.id != null && port.name == name);
    return id != null && same.length == 1 ? same.single : null;
  }

  @override
  bool operator ==(Object other) =>
      other is MidiPort && other.id == id && other.name == name;
  @override
  int get hashCode => Object.hash(id, name);
}

/// What a knob, fader or key of a control surface sends.
enum MidiKind { control, note, bend }

typedef MidiAddress = ({MidiKind kind, int channel, int number});

String midiAddressLabel(MidiAddress address) => [
  switch (address.kind) {
    MidiKind.control => 'CC ${address.number}',
    MidiKind.note => 'Note ${address.number}',
    MidiKind.bend => 'Pitch',
  },
  if (address.channel != 1 || address.kind == MidiKind.bend)
    '${address.channel}',
].join(' · ');

/// What a control changes on a strip, or [action] for a button.
enum MidiPart {
  level('Fader'),
  mute('Mute'),
  solo('Solo'),
  select('Select'),
  action('Button');

  final String label;
  const MidiPart(this.label);
}

/// What a control of the surface stands for: a strip by its place on the
/// screen, a certain strip, the main strip, a group fader or a button.
@immutable
class MidiTarget {
  final MidiPart part;
  final int? place;
  final String? strip;
  final List<String> group;
  final ButtonAction? action;

  const MidiTarget.place(this.part, int this.place)
    : strip = null,
      group = const [],
      action = null;
  const MidiTarget.strip(this.part, String this.strip)
    : place = null,
      group = const [],
      action = null;
  const MidiTarget.main(this.part)
    : place = null,
      strip = null,
      group = const [],
      action = null;
  const MidiTarget.group(this.part, this.group)
    : place = null,
      strip = null,
      action = null;
  const MidiTarget.action(ButtonAction this.action)
    : part = MidiPart.action,
      place = null,
      strip = null,
      group = const [];

  Map<String, Object> toJson() => {
    'part': part.name,
    'place': ?place,
    'strip': ?strip,
    if (group.isNotEmpty) 'group': group,
    'action': ?action?.toJson(),
  };

  static MidiTarget? _decode(Map<Object?, Object?> data) {
    final part = MidiPart.values
        .where((part) => part.name == data['part'])
        .firstOrNull;
    if (part == null) return null;
    if (part == MidiPart.action) {
      final action = ButtonAction.decode(data['action']);
      return action == null ? null : MidiTarget.action(action);
    }
    return switch (data) {
      {'place': final int place} when place >= 0 => MidiTarget.place(
        part,
        place,
      ),
      {'strip': final String strip} => MidiTarget.strip(part, strip),
      {'group': final List<Object?> group}
          when group.isNotEmpty && group.every((key) => key is String) =>
        MidiTarget.group(part, List.unmodifiable(group.cast<String>())),
      // Only one that names nothing is the main strip. A damaged one would
      // otherwise move or mute it.
      _ when const ['place', 'strip', 'group'].any(data.containsKey) => null,
      _ => MidiTarget.main(part),
    };
  }

  @override
  bool operator ==(Object other) =>
      other is MidiTarget &&
      other.part == part &&
      other.place == place &&
      other.strip == strip &&
      (identical(other.action, action) ||
          other.action != null &&
              action != null &&
              other.action!.sameControl(action!) &&
              other.action!.level == action!.level) &&
      listEquals(other.group, group);
  @override
  int get hashCode =>
      Object.hash(part, place, strip, action?.target, Object.hashAll(group));
}

/// A strip on the screen: its key, or the channels of a group fader.
typedef MidiPlace = ({String? strip, PagePiece? group});

/// Where a level is that a control moves.
typedef _MidiLevel = ({Object id, String name, double now});

/// A fader or knob of the surface.
class _MidiHand {
  Object? level;

  /// Where it is, as far as is known.
  double? at;

  /// It moves the level. Until it was where the level is, it does not.
  bool holds = false;
  final idle = Stopwatch();

  /// Where its motor was sent, and since when.
  double? sent;
  final travel = Stopwatch();
}

enum MidiStatus { off, searching, on }

/// A control surface on this device. It uses the same guarded controls as a
/// finger on the screen. The shell is the only poller.
class MidiControls extends ChangeNotifier {
  MidiControls._(this._mixer) {
    _mixer.addListener(_strips.clear);
  }
  final MixerController _mixer;
  LocalMidiEngine? get _api => _mixer.store.localMidi;
  bool get supported => _api != null;
  bool _disposed = false;

  /// Runs a button, and tells whether it is on. The screens know how.
  void Function(ButtonAction action)? onAction;

  /// Whether this device is in a mix of its own, where there are only levels.
  bool Function()? onlyLevels;
  bool? Function(ButtonAction action)? actionState;

  /// The strips in view, in the order they are on the screen.
  List<MidiPlace> places = const [];

  // --- saved ------------------------------------------------------------------
  bool _loaded = false;
  bool _on = false;
  bool _motor = false;
  MidiPort? _input, _output;

  /// No device was chosen on purpose, so none is taken by itself.
  bool _declined = false;
  final _targets = <MidiAddress, MidiTarget>{};

  bool get on => _on;

  /// The faders of the surface follow the mixer by themselves.
  bool get motor => _motor;
  MidiPort? get input => _input;
  MidiPort? get output => _output;
  MidiAddress? addressOf(MidiTarget target) =>
      _targets.entries.where((entry) => entry.value == target).firstOrNull?.key;

  void _load() {
    if (_loaded) return;
    final saved = PrefsService.instance.midiSetup;
    if (saved == null) return;
    _loaded = true;
    try {
      if (jsonDecode(saved) case final Map data) {
        _on = data['on'] == true;
        _motor = data['motor'] == true;
        _input = MidiPort._decode(data['input']);
        _declined = data['input'] == 'none';
        _output = MidiPort._decode(data['output']);
        for (final row in data['controls'] as List? ?? const []) {
          if (row case {
            'kind': final String name,
            'channel': final int channel,
            'number': final int number,
            'target': final Map target,
          }) {
            final kind = MidiKind.values
                .where((kind) => kind.name == name)
                .firstOrNull;
            final found = MidiTarget._decode(target);
            // One that no device can send would end the connection.
            final fits =
                channel >= 1 &&
                channel <= 16 &&
                number >= 0 &&
                number < (kind == MidiKind.control ? 120 : 128);
            if (kind != null && found != null && fits) {
              _targets[(kind: kind, channel: channel, number: number)] = found;
            }
          }
        }
      }
    } catch (_) {
      // What was read before the error stays.
    }
  }

  void _save() => unawaited(
    PrefsService.instance
        .setMidiSetup(
          jsonEncode({
            'on': _on,
            'motor': _motor,
            'input': ?_declined ? 'none' : _input?.toJson(),
            'output': ?_output?.toJson(),
            'controls': [
              for (final MapEntry(key: at, value: target) in _targets.entries)
                {
                  'kind': at.kind.name,
                  'channel': at.channel,
                  'number': at.number,
                  'target': target.toJson(),
                },
            ],
          }),
        )
        .catchError((_) {}),
  );

  void _changed() {
    if (!_disposed) notifyListeners();
  }

  // --- ports ------------------------------------------------------------------
  int? _token;

  /// The lights are connected too. They can come later than the input, or be
  /// left out.
  bool _lights = false;
  bool _busy = false;
  List<MidiPort> _inputs = const [], _outputs = const [];
  List<MidiPort> get inputs => _inputs;
  List<MidiPort> get outputs => _outputs;
  String? _problem;

  /// Why the surface does not work now, or null.
  String? get problem => _problem;
  MidiStatus get status => !_on || _input == null
      ? MidiStatus.off
      : _token == null
      ? MidiStatus.searching
      : MidiStatus.on;

  /// Since the last try to connect the device, or a part that is not there.
  final _looked = Stopwatch();
  static const _lookAgain = Duration(seconds: 3);

  Future<Map<String, dynamic>> _request(Map<String, Object?> request) async {
    final api = _api;
    if (api == null) throw const FormatException('MIDI unavailable');
    final reply = jsonDecode(await api.surfaceMidi(jsonEncode(request)));
    if (reply is! Map<String, dynamic>) {
      throw const FormatException('MIDI unavailable');
    }
    if (reply['error'] case final String error) throw FormatException(error);
    return reply;
  }

  Future<void> _readPorts() async {
    final reply = await _request({'op': 'ports'});
    List<MidiPort> ports(String key) => List.unmodifiable([
      for (final row in reply[key] as List? ?? const []) ?MidiPort._decode(row),
      if (reply['virtual_ports'] == true) const MidiPort.virtual(),
    ]);
    _inputs = ports('inputs');
    _outputs = ports('outputs');
  }

  /// Reads which devices there are. The only one is chosen by itself, until
  /// "No device" was chosen.
  Future<void> look() async {
    _load();
    // Not between a question to the device and its answer.
    while (_busy && !_disposed) {
      await Future<void>.delayed(const Duration(milliseconds: 20));
    }
    if (_disposed || !supported) return;
    _busy = true;
    try {
      await _readPorts();
      if (_input == null && !_declined) {
        // Linux has a port that only passes on what other programs send.
        final devices = _inputs
            .where(
              (port) =>
                  port.id != null && !port.name.startsWith('Midi Through'),
            )
            .toList();
        if (devices.length == 1) {
          _busy = false;
          choose(input: devices.single);
        }
      }
      if (_token == null) _problem = null;
    } catch (error) {
      _report(error);
    } finally {
      _busy = false;
      _changed();
    }
  }

  void _report(Object error) =>
      _problem = error is FormatException
      ? plainError(error.message, fallback: 'MIDI unavailable')
      : 'MIDI unavailable';

  void choose({required MidiPort? input}) {
    _input = input;
    _declined = input == null;
    _on = input != null;
    if (!_on) stopLearning();
    // Most devices have an output with the same name for their lights. With
    // two of the same device, the name does not tell which one it is.
    final same = _outputs
        .where((port) => input?.id != null && port.name == input!.name)
        .toList();
    _output =
        same.where((port) => port.id == input!.id).firstOrNull ??
        (same.length == 1 ? same.single : null);
    _reopen();
  }

  void chooseOutput(MidiPort? output) {
    _output = output;
    _reopen();
  }

  void setMotor(bool motor) {
    _motor = motor;
    _reopen();
  }

  void setOn(bool on) {
    _on = on;
    if (!on) stopLearning();
    _reopen();
  }

  void _reopen() {
    _save();
    _looked.reset();
    _looked.stop();
    _problem = null;
    _close();
    _changed();
  }

  void _close() {
    final token = _token;
    _token = null;
    _lights = false;
    _hands.clear();
    _down.clear();
    _sent.clear();
    if (token != null) {
      unawaited(
        _request({'op': 'close', 'token': token})
            .then<void>((_) {}, onError: (_) {}),
      );
    }
  }

  /// Closes the ports, for the end of the app.
  void end() => _close();

  Future<void> _open() async {
    if (_looked.isRunning && _looked.elapsed < _lookAgain) return;
    _looked
      ..reset()
      ..start();
    await _readPorts();
    final input = _input?._among(_inputs);
    if (input == null) {
      _problem = '${_input?.name} is not connected';
      return;
    }
    final output = _output?._among(_outputs);
    final asked = (_input, _output);
    final reply = await _request({
      'op': 'open',
      'input': input.toJson(),
      'output': output?.toJson(),
    });
    final token = reply['token'] as int;
    if (_disposed || !_on || asked != (_input, _output)) {
      _token = token;
      _close();
      return;
    }
    _token = token;
    _lights = output != null;
    _problem = null;
  }

  /// Connects again once lights that were not there are.
  Future<void> _findLights() async {
    if (_output == null || _lights || _looked.elapsed < _lookAgain) return;
    _looked.reset();
    final token = _token;
    await _readPorts();
    if (token == null || _token != token) return;
    if (_output?._among(_outputs) == null) return;
    _looked
      ..stop()
      ..reset();
    _close();
  }

  // --- learn ------------------------------------------------------------------
  MidiTarget? _learning;

  /// The levels that keys of the surface set.
  List<ButtonAction> get levels => [
    for (final target in _targets.values)
      if (target.action case final action?
          when action.kind == ButtonKind.level)
        action,
  ];

  /// The target that takes the next control that is moved.
  MidiTarget? get learning => _learning;

  /// Controls that were just learned. They can still be moving.
  final _learned = <MidiAddress>{};

  /// What to learn next after a target.
  MidiTarget? Function(MidiTarget target)? _next;

  void learn(
    MidiTarget target, {
    MidiTarget? Function(MidiTarget target)? next,
  }) {
    final old = _targets.values.where((old) => old == target).firstOrNull;
    // A recall that has a control keeps how it was set up.
    _learning = old?.action?.ask == false
        ? MidiTarget.action(target.action!.withAsk(false))
        : target;
    _next = next;
    _learned.clear();
    _changed();
  }

  /// Whether the recall that is learned asks before it starts. Null for
  /// everything else.
  bool? get learningAsks => switch (_learning?.action) {
    final action? when action.kind.recalls => action.ask,
    _ => null,
  };

  void setLearningAsks(bool ask) {
    final action = _learning?.action;
    if (action == null || !action.kind.recalls) return;
    final target = _learning = MidiTarget.action(action.withAsk(ask));
    if (addressOf(target) case final address?) {
      _targets[address] = target;
      _save();
    }
    _changed();
  }

  void stopLearning() {
    if (_learning == null) return;
    _learning = null;
    _next = null;
    _learned.clear();
    _changed();
  }

  void forget(MidiTarget target) {
    _targets.removeWhere((_, other) => other == target);
    _sent.clear();
    _save();
    _changed();
  }

  void forgetAll() {
    stopLearning();
    _targets.clear();
    _sent.clear();
    _save();
    _changed();
  }

  void _learn(MidiAddress address, double value) {
    final target = _learning!;
    final fits = target.part == MidiPart.level
        ? address.kind != MidiKind.note
        : address.kind != MidiKind.bend && value >= .5;
    if (!fits || _learned.contains(address)) return;
    _targets
      ..removeWhere((_, other) => other == target)
      ..[address] = target;
    _learned.add(address);
    _hands.remove(address);
    _sent.clear();
    _save();
    _learning = _next?.call(target);
    if (_learning == null) _learned.clear();
    hapticTick();
  }

  // --- strips -----------------------------------------------------------------
  /// Worked out once until the mixer page changes.
  final _strips = <String, MixerChannel?>{};

  MixerChannel? _stripOf(MidiTarget target) {
    if (target.group.isNotEmpty) return null;
    final key = target.place == null
        ? target.strip
        : places.elementAtOrNull(target.place!)?.strip;
    if (key == null) {
      return target.place == null && target.strip == null
          ? _strips[''] ??= _mixer.master
          : null;
    }
    return _strips.putIfAbsent(
      key,
      () => isSpace(key) ? null : _mixer.pieceStrip(key),
    );
  }

  GroupFader? _groupOf(MidiTarget target) {
    final members = target.group.isNotEmpty
        ? target.group
        : target.place == null
        ? null
        : places.elementAtOrNull(target.place!)?.group?.members;
    return members == null ? null : _mixer.groupFaderOf(members);
  }

  bool get _offline =>
      mixerProviderPolicy(_mixer.store.engine.driver).offlineValues;

  /// The faders and mutes of this connection were read. Before that they are
  /// empty or those of the last one, so nothing is sent to the surface and
  /// nothing on it can find its level.
  bool get _levelsRead =>
      _offline || _mixer.store.engine.loadProgress?.levelsReady == true;

  /// This one was read too, as a reply can be missing.
  bool _isRead(MixerChannel strip, String field) {
    final store = _mixer.store, channel = strip.channel;
    if (_offline) return true;
    if (strip.master || channel == null) return store.masterControlKnown(field);
    return field == 'fader'
        ? store.mixerFaderKnown(channel)
        : store.engine.valueKnown(channel, field);
  }

  /// Null when there is none, or when it is not read yet. The ID is another
  /// one after the mixer was connected again, so a control has to find the
  /// level again before it moves it.
  _MidiLevel? _levelOf(MidiTarget target) {
    if (!_levelsRead) return null;
    final session = _mixer.store.connectionEpoch;
    if (_groupOf(target) case final group?) {
      return !group.canMove
          ? null
          : (
              id: (session, group.key),
              name: 'Group',
              now: MixerFaderScale.fromEngine(group.level.value),
            );
    }
    final strip = _stripOf(target);
    if (strip == null ||
        // The strips in view show gain now, so a control that follows them
        // must not move a level that nobody sees.
        _mixer.gainOnFaders && target.place != null && !strip.master ||
        _mixer.faderScope(strip) == null ||
        !_isRead(strip, 'fader')) {
      return null;
    }
    final level = _mixer.faderNoteOf(strip.channel, strip.master).value;
    return !level.isFinite
        ? null
        : (
            id: (session, strip.key, _mixer.store.mixerFaderDestination),
            name: strip.name,
            now: MixerFaderScale.fromEngine(level),
          );
  }

  // --- in ---------------------------------------------------------------------
  final _hands = <MidiAddress, _MidiHand>{};

  /// Keys that are held down.
  final _down = <MidiAddress>{};
  final _movedGroups = <GroupFader>{};

  /// A control that has to go to its level first, and which way.
  ({String name, bool up})? get pickup => _pickup;
  ({String name, bool up})? _pickup;
  final _pickupShown = Stopwatch();

  static const _near = .03;
  static const _settled = Duration(seconds: 1);

  /// How long a motor can take. What the surface sends meanwhile is its own
  /// movement and not a finger.
  static const _travels = Duration(milliseconds: 400);

  /// Moves a level to the last of [values], the places a control was at since
  /// the last time. This is the only way from a control to a level. It writes
  /// nothing until the control was at the level or passed it, and that starts
  /// again with every device, connection, page and mix.
  void _move(MidiAddress address, MidiTarget target, List<double> values) {
    final level = _levelOf(target);
    if (level == null) {
      _unused(address, values.last);
      return;
    }
    final hand = _hands[address] ??= _MidiHand();
    if (hand.level != level.id) {
      hand
        ..level = level.id
        ..holds = false;
    }
    final value = values.last;
    if (hand.sent case final sent?) {
      final travels = hand.travel.elapsed < _travels;
      if (travels || values.every((value) => value == sent)) {
        hand.at = value;
        return;
      }
      hand.sent = null;
    }
    _sent.remove(address);
    // Moved by someone else since.
    if (hand.holds &&
        hand.idle.elapsed > _settled &&
        hand.at != null &&
        (hand.at! - level.now).abs() > _near) {
      hand.holds = false;
    }
    for (final value in values) {
      final before = hand.at;
      hand
        ..holds =
            hand.holds ||
            (value - level.now).abs() <= _near ||
            before != null && (before - level.now) * (value - level.now) < 0
        ..at = value;
    }
    hand.idle
      ..reset()
      ..start();
    if (!hand.holds) {
      _pickup = (name: level.name, up: value < level.now);
      _pickupShown
        ..reset()
        ..start();
      return;
    }
    _pickup = null;
    if (_groupOf(target) case final group?) {
      group.beginPosition()(value);
      _movedGroups.add(group);
    } else if (_stripOf(target) case final strip?) {
      _mixer.beginPositionEdit(strip)(value);
    }
  }

  /// A control was moved while its level could not be. It has to find it
  /// again, or the level would jump to it later.
  void _unused(MidiAddress address, double value) {
    _sent.remove(address);
    _hands[address]
      ?..holds = false
      ..at = value;
  }

  void _press(MidiTarget target) {
    if (onlyLevels?.call() == true) return;
    if (target.action case final action?) return onAction?.call(action);
    if (_groupOf(target) case final group?) {
      if (target.part == MidiPart.mute) group.toggleMute();
      return;
    }
    final strip = _stripOf(target);
    if (strip == null) return;
    switch (target.part) {
      case MidiPart.mute:
        _mixer.toggleMute(strip);
      case MidiPart.solo:
        _mixer.toggleSolo(strip);
      case MidiPart.select:
        _mixer.select(strip);
      case MidiPart.level || MidiPart.action:
        break;
    }
  }

  static (MidiAddress, double)? _read(Object? message) {
    if (message case [final int status, final int first, final int second]) {
      final channel = 1 + (status & 0x0f);
      return switch (status & 0xf0) {
        0x80 => ((kind: MidiKind.note, channel: channel, number: first), 0),
        0x90 => (
          (kind: MidiKind.note, channel: channel, number: first),
          second == 0 ? 0 : 1,
        ),
        0xb0 => (
          (kind: MidiKind.control, channel: channel, number: first),
          second / 127,
        ),
        0xe0 => (
          (kind: MidiKind.bend, channel: channel, number: 0),
          (second << 7 | first) / 16383,
        ),
        _ => null,
      };
    }
    return null;
  }

  void _receive(List<Object?> events) {
    final moves = <MidiAddress, List<double>>{};
    for (final event in events) {
      final read = _read(event);
      if (read == null) continue;
      final (address, value) = read;
      if (_learning != null) {
        _hands.remove(address);
        _learn(address, value);
        continue;
      }
      final target = _targets[address];
      if (target == null) continue;
      if (target.part == MidiPart.level) {
        (moves[address] ??= []).add(value);
        continue;
      }
      // The device can have changed its light by itself.
      _sent.remove(address);
      if (value < .5) {
        _down.remove(address);
      } else if (_down.add(address) &&
          // The recorder needs no mixer.
          (_live ||
              target.action?.kind == ButtonKind.recorder &&
                  !_mixer.edit.active)) {
        _press(target);
      }
    }
    if (_live) {
      for (final MapEntry(key: address, value: values) in moves.entries) {
        _move(address, _targets[address]!, values);
      }
    } else {
      // A motor goes back to its level later.
      for (final MapEntry(key: address, value: values) in moves.entries) {
        _unused(address, values.last);
      }
    }
    if (moves.isEmpty) {
      for (final group in _movedGroups) {
        group.settle();
      }
      _movedGroups.clear();
    }
  }

  bool get _live => _mixer.connected && !_mixer.edit.active;

  // --- out --------------------------------------------------------------------
  /// What the device shows now.
  final _sent = <MidiAddress, int>{};
  static const _mostSent = 128;

  bool _lit(MidiTarget target) {
    if (target.action case final action?) {
      return actionState?.call(action) ?? false;
    }
    if (_groupOf(target) case final group?) {
      return target.part == MidiPart.mute && group.muted;
    }
    final strip = _stripOf(target);
    if (strip == null) return false;
    return switch (target.part) {
      MidiPart.mute => _mixer.muteNoteOf(strip.channel, strip.master).value,
      MidiPart.solo =>
        _mixer.soloNoteOf(strip.master ? -1 : strip.channel ?? -1).value,
      MidiPart.select => _mixer._selectedKey == strip.key,
      MidiPart.level || MidiPart.action => false,
    };
  }

  /// Whether there is something here whose level or light is not known. That
  /// is left as it is on the device. Only an empty place goes dark.
  bool _unknown(MidiTarget target) {
    if (target.part == MidiPart.action) return false;
    if (_groupOf(target) case final group?) {
      return group.waiting ||
          target.part == MidiPart.level &&
              group.channels.isNotEmpty &&
              !group.canMove;
    }
    final strip = _stripOf(target);
    return strip != null &&
        switch (target.part) {
          MidiPart.level => _levelOf(target) == null,
          MidiPart.mute => !_isRead(strip, 'mute'),
          _ => false,
        };
  }

  /// What has to change on the device. Lights and motor faders get nothing
  /// until the levels of the mixer are read, also after it was connected again.
  List<List<int>> _feedback() {
    if (!_lights || _learning != null || !_live || !_levelsRead) {
      return const [];
    }
    final messages = <List<int>>[];
    for (final MapEntry(key: address, value: target) in _targets.entries) {
      if (messages.length >= _mostSent) break;
      if (_unknown(target)) continue;
      final channel = address.channel - 1;
      final int value;
      if (target.part == MidiPart.level) {
        final hand = _hands[address];
        // A finger is on it.
        if (hand != null &&
            hand.idle.isRunning &&
            hand.idle.elapsed < _settled) {
          continue;
        }
        final level = _levelOf(target);
        final now = level?.now ?? 0.0;
        final steps = address.kind == MidiKind.bend ? 16383 : 127;
        value = (now * steps).round();
        if (_sent[address] == value) continue;
        if (_motor && level != null) {
          // It is at the level now, but only as far as is known. A finger
          // still has to move it from there.
          final moved = _hands[address] ??= _MidiHand();
          moved
            ..level = level.id
            ..at = value / steps
            ..sent = value / steps
            ..holds = false
            ..travel.reset()
            ..travel.start();
        }
      } else {
        value = _lit(target) ? 127 : 0;
        if (_sent[address] == value) continue;
      }
      _sent[address] = value;
      messages.add(switch (address.kind) {
        MidiKind.control => [0xb0 | channel, address.number, value],
        MidiKind.note => [0x90 | channel, address.number, value],
        MidiKind.bend => [0xe0 | channel, value & 127, value >> 7],
      });
    }
    return messages;
  }

  // --- tick -------------------------------------------------------------------
  /// Called by the shell after it has read the mixer.
  Future<void> tick() async {
    if (_disposed || _busy || !supported) return;
    _load();
    if (!_on || _input == null) return;
    final before = (_token, _problem, _learning, _pickup);
    _busy = true;
    try {
      final token = _token;
      if (token == null) {
        await _open();
      } else {
        final reply = await _request({
          'op': 'poll',
          'token': token,
          'send': _feedback(),
        });
        if (!_disposed && _token == token) {
          _receive(reply['events'] as List? ?? const []);
          await _findLights();
        }
      }
    } catch (error) {
      if (!_disposed) {
        _report(error);
        _close();
      }
    } finally {
      _busy = false;
    }
    if (_pickupShown.elapsed > const Duration(seconds: 2)) {
      _pickup = null;
      _pickupShown
        ..stop()
        ..reset();
    }
    if (before != (_token, _problem, _learning, _pickup)) _changed();
  }

  /// A finger, a scene or another page took over. Every control has to find
  /// its level again.
  void release() {
    for (final hand in _hands.values) {
      hand.holds = false;
    }
    if (_motor) _sent.clear();
  }

  @override
  void dispose() {
    _disposed = true;
    _mixer.removeListener(_strips.clear);
    _close();
    super.dispose();
  }
}
