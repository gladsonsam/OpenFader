import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../../u4law.dart';
import '../controller.dart';
import '../custom_buttons.dart';
import '../store.dart';
import 'banks.dart';
import 'button_face.dart';
import 'hold_to_edit.dart';
import 'layout_gestures.dart' show EmptySlot;

/// What a button does now. It reads and changes the same things as the normal
/// controls, so their limits and questions count here too.
class _ButtonNow {
  final String name;

  /// The words on the button, where they are not the kind and [name].
  final String? label, place;

  /// Lights like a mute.
  final bool mutes;

  /// What the mixer reports. Null has no on and off, or is not known.
  final bool? on;

  /// False while [on] is only what was asked for.
  final bool confirmed;

  /// Why it does nothing now.
  final String? reason;

  /// There is nothing here for it to act on, so it is not shown.
  final bool gone;

  /// Has to be confirmed first.
  final MixerActionReview? review;

  /// Ends when what was confirmed is done, with what went wrong.
  final Future<String?> Function()? result;

  /// Which mix the change is for.
  final String? mix;

  /// Returns what went wrong.
  final FutureOr<String?> Function()? act;
  const _ButtonNow(
    this.name, {
    this.label,
    this.place,
    this.mutes = false,
    this.on,
    this.confirmed = true,
    this.reason,
    this.gone = false,
    this.review,
    this.result,
    this.mix,
    this.act,
  });

  /// Whether it can act for as long as it is held.
  bool get holds => reason == null && review == null && on != null;

  static _ButtonNow of(MixerController controller, ButtonAction action) {
    final now = _read(controller, action);
    // The recorder needs no mixer.
    if (controller.connected || action.kind == ButtonKind.recorder) return now;
    return _ButtonNow(
      now.name,
      label: now.label,
      place: now.place,
      mutes: now.mutes,
      on: null,
      mix: now.mix,
      reason: 'Mixer disconnected',
      gone: now.gone,
    );
  }

  static _ButtonNow _read(MixerController controller, ButtonAction action) {
    final store = controller.store;
    final engine = store.engine;
    final policy = engine.clientPolicy;
    // Until the mixer and the rights are known, nothing counts as missing.
    final known =
        engine.capsReady && engine.strips.isNotEmpty && policy?.waiting != true;
    _ButtonNow missing(String reason, {bool read = true}) =>
        _ButtonNow(action.name, reason: reason, gone: known && read);
    switch (action.kind) {
      case ButtonKind.mute || ButtonKind.solo:
        final (ch, reason) = controller.buttonStrip(action.target);
        if (ch == null) {
          // The main strip is a tap away on the main mix.
          return store.accessTargetAllowed(action.target) &&
                  store.busRows.any((row) => row.id == action.target)
              ? _ButtonNow(action.name, reason: reason)
              : missing(reason!);
        }
        final at = ch.master ? -1 : ch.channel ?? -1;
        final field = action.kind == ButtonKind.solo ? 'solo' : 'mute';
        // The same rule as for the key on the strip.
        final open =
            !store.controlLocked(at, field) &&
            (ch.master || store.stripOffers(at, field));
        if (action.kind == ButtonKind.mute &&
            ch.master &&
            !store.showMasterMute) {
          return missing('This mix has no mute');
        }
        final ready = store.controlReadyNote(at).value;
        if (action.kind == ButtonKind.solo) {
          if (ch.master && !store.showMasterSolo) {
            return missing('This mix has no solo');
          }
          return _ButtonNow(
            ch.name,
            on: controller.soloNoteOf(at).value,
            reason: ready & 8 != 0 ? null : store.soloUnavailableReason(at),
            gone: ready & 8 == 0 && !open && known,
            review: store.soloReview(at),
            act: () {
              controller.toggleSolo(ch);
              return null;
            },
          );
        }
        final can = ready & 2 != 0;
        final locked = controller.muteLocked(ch);
        final destination = store.mixerFaderDestination;
        return _ButtonNow(
          ch.name,
          on: can
              ? controller.muteNoteOf(ch.channel, ch.master).value
              : null,
          confirmed: at < 0 || store.muteConfirmed(at),
          mix: ch.master || !store.surfaceMuteOffered(at)
              ? null
              : controller.sendsOnFadersBusName,
          reason: can
              ? locked
                    ? 'Mute locked. Hold Mute on the strip to unlock.'
                    : null
              : 'Mute unavailable',
          gone: !can && !open && known,
          act: () {
            controller.toggleMute(
              ch,
              guard: () => store.mixerFaderDestination == destination,
            );
            return null;
          },
        );
      case ButtonKind.level:
        final (level, reason) = controller.buttonLevel(action);
        if (level == null) {
          return action.mix == null &&
                  store.accessTargetAllowed(action.target) &&
                  store.busRows.any((row) => row.id == action.target)
              ? _ButtonNow(action.name, reason: reason)
              : missing(reason!);
        }
        final ready = level.ready, open = level.open;
        return _ButtonNow(
          level.strip.name,
          label: buttonLevelText(action),
          mix: level.mixName,
          on: level.now.isFinite ? level.isAt(action.level!) : null,
          confirmed: level.confirmed,
          reason: ready
              ? null
              : open
              ? 'Level unavailable'
              : 'Level locked',
          gone: !ready && !open && known,
          act: () {
            final seconds = action.fade;
            if (seconds != null && level.fades) {
              return level.fadeTo(action.level!, seconds, owner: action);
            }
            level.setDb(action.level!);
            return null;
          },
        );
      case ButtonKind.muteGroup:
        final index = int.tryParse(action.target) ?? -1;
        if (index < 0 || index >= controller.muteGroupCount) {
          return missing('Not on this mixer');
        }
        if (!controller.muteGroupOpen(index)) return missing('Limited for you');
        final group = store.muteGroup(index);
        return _ButtonNow(
          controller.muteGroupLabel(index),
          on: group.muted,
          reason: group.toggle == null && group.review == null
              ? group.reason ?? 'Group unavailable'
              : group.reason,
          review: group.review,
          act: () {
            group.toggle?.call();
            return null;
          },
        );
      case ButtonKind.page:
        final page = controller.pages
            .where((page) => page.key == action.target)
            .firstOrNull;
        if (page == null) return missing('This page is gone');
        if (store.sendsOnFaders &&
            page.key != controller.selectionKey &&
            !controller.hasContent(page.page)) {
          return missing('No sends to ${store.masterName}');
        }
        return _ButtonNow(
          page.page.name,
          on: page.key == controller.selectionKey,
          act: () {
            unawaited(controller.openPage(page.key));
            return null;
          },
        );
      case ButtonKind.mix:
        final row = store.busRows
            .where((row) => row.id == action.target)
            .firstOrNull;
        if (row == null) return missing('Not on this mixer');
        return _ButtonNow(
          row.name,
          on: row.active,
          act: () {
            store.selectBus(row.id);
            return null;
          },
        );
      case ButtonKind.undo:
        final last = store.undoName.value;
        return _ButtonNow(
          last ?? action.name,
          reason: last == null ? 'Nothing to undo' : null,
          act: store.undoChange,
        );
      case ButtonKind.effect ||
          ButtonKind.tap ||
          ButtonKind.scene ||
          ButtonKind.sceneStep ||
          ButtonKind.snapshot ||
          ButtonKind.recorder:
        final recorder = action.kind == ButtonKind.recorder;
        final library =
            action.kind == ButtonKind.scene ||
            action.kind == ButtonKind.sceneStep ||
            action.kind == ButtonKind.snapshot;
        final targets = controller.buttonTargets?.targets ?? const [];
        final target = targets
            .where((t) => t.kind == action.kind && t.key == action.target)
            .firstOrNull;
        if (target == null) {
          return missing(
            action.kind == ButtonKind.sceneStep
                ? 'No scenes in this show'
                : recorder
                ? 'No recorder here'
                : library
                ? 'No longer in the library'
                : 'Not on this mixer now',
            // The library and the effects arrive after the mixer itself.
            read: recorder
                ? true
                : library
                ? engine.localLibrary != null
                : engine.fxSlotCount == 0 && engine.fx.isEmpty ||
                      targets.any(
                        (t) =>
                            t.kind == ButtonKind.effect ||
                            t.kind == ButtonKind.tap,
                      ),
          );
        }
        return _ButtonNow(
          target.name,
          label: target.label,
          place: target.place,
          mutes: target.mutes,
          on: target.on,
          reason: target.reason,
          review: target.review,
          result: target.result,
          act: target.act,
        );
    }
  }

  /// For what a button shows, which few steps of a moving fader change.
  static Listenable shown(MixerController controller, ButtonAction action) {
    final level = action.kind == ButtonKind.level
        ? controller.buttonLevel(action).$1
        : null;
    return level == null
        ? changes(controller, action)
        : _LevelShown(controller, level, action.level!);
  }

  static Listenable changes(MixerController controller, ButtonAction action) {
    final ch = switch (action.kind) {
      ButtonKind.mute ||
      ButtonKind.solo => controller.buttonStrip(action.target).$1,
      _ => null,
    };
    final at = ch == null || ch.master ? -1 : ch.channel ?? -1;
    final level = action.kind == ButtonKind.level
        ? controller.buttonLevel(action).$1
        : null;
    return Listenable.merge([
      controller,
      ?controller.buttonTargets?.changes,
      if (action.kind == ButtonKind.undo) controller.store.undoName,
      if (level != null) ...[
        ?level.changes,
        controller.store.controlReadyNote(
          level.strip.master ? -1 : level.strip.channel ?? -1,
        ),
      ],
      if (ch != null) ...[
        controller.store.controlReadyNote(at),
        action.kind == ButtonKind.mute
            ? controller.muteNoteOf(ch.channel, ch.master)
            : controller.soloNoteOf(at),
      ],
    ]);
  }
}

/// Tells when a fader comes to [db] or leaves it, not each step on its way.
class _LevelShown implements Listenable {
  final Listenable _content, _steps;
  final ButtonLevel level;
  final double db;
  final _heard = <VoidCallback, ({VoidCallback content, VoidCallback step})>{};

  _LevelShown(MixerController controller, this.level, this.db)
    : _content = Listenable.merge([
        controller,
        ?controller.buttonTargets?.changes,
      ]),
      _steps = Listenable.merge([
        ?level.changes,
        controller.store.controlReadyNote(
          level.strip.master ? -1 : level.strip.channel ?? -1,
        ),
      ]);

  (bool?, bool, bool) _look() => (
    level.now.isFinite ? level.isAt(db) : null,
    level.ready,
    level.open,
  );

  @override
  void addListener(VoidCallback listener) {
    removeListener(listener);
    var seen = _look();
    final heard = (
      content: () {
        seen = _look();
        listener();
      },
      step: () {
        final now = _look();
        if (now == seen) return;
        seen = now;
        listener();
      },
    );
    _heard[listener] = heard;
    _content.addListener(heard.content);
    _steps.addListener(heard.step);
  }

  @override
  void removeListener(VoidCallback listener) {
    final heard = _heard.remove(listener);
    if (heard == null) return;
    _content.removeListener(heard.content);
    _steps.removeListener(heard.step);
  }
}

/// What several steps that switch to and fro do now, read from the mixer.
class _AllNow {
  /// The steps that can be used now, and why each of the others cannot.
  final usable = <ButtonAction>[];
  final left = <String>[];

  /// How many of [usable] are on.
  int lit = 0;
  late final ConsoleKeyTone tone;

  _AllNow(MixerController controller, List<ButtonAction> steps) {
    final tones = <ConsoleKeyTone>{};
    for (final step in steps) {
      final now = _ButtonNow.of(controller, step);
      tones.add(switch (step.kind) {
        ButtonKind.mute || ButtonKind.muteGroup => ConsoleKeyTone.mute,
        ButtonKind.solo => ConsoleKeyTone.solo,
        _ => now.mutes ? ConsoleKeyTone.mute : ConsoleKeyTone.accent,
      });
      if (now.reason == null && now.on != null && !now.gone) {
        usable.add(step);
        if (now.on!) lit++;
      } else if (!now.gone) {
        left.add(
          '${buttonActionLabel(step)}. ${now.reason ?? 'Its state is not known'}',
        );
      }
    }
    tone = tones.length == 1 ? tones.single : ConsoleKeyTone.accent;
  }

  bool get on => usable.isNotEmpty && lit == usable.length;
  bool get partly => lit > 0 && !on;
  String get reason => left.firstOrNull ?? 'Not on this mixer';
}

/// A change that lasts as long as a button is held. It outlives the button, so
/// a page that closes under the finger does not leave the change behind.
abstract interface class _Holding {
  void release();
}

/// The control of [action], however many buttons have it.
Object _controlOf(ButtonAction action) =>
    (action.kind, action.target, action.mix);

/// Whether what was let go can be sent, or read, now.
bool _answers(MixerController controller, Object session) =>
    controller.connected &&
    !controller.store.engine.mixerSilent &&
    controller.store.connectionEpoch == session;

/// A level that goes back to the one before, unless somebody moved it since.
class _HeldLevel implements _Holding {
  static final _all = <_HeldLevel>{};

  final Object button;
  final MixerController controller;
  final ButtonAction action;
  final Object _session;

  /// Where the fader was, where it was sent, and what it showed at once, which
  /// is less where this device has a limit.
  double _before;
  final double _sent;
  double _shown;

  /// The main fader belongs to the open mix.
  final bool _ofMix;
  final Listenable _changes;
  Timer? _patience;
  bool _done = false;

  _HeldLevel._(this.button, this.controller, this.action, ButtonLevel level)
    : _session = controller.store.connectionEpoch,
      _before = level.now,
      _shown = level.now,
      _sent = dbToPos(action.level!),
      _ofMix = level.strip.master,
      _changes = _ButtonNow.changes(controller, action);

  /// Null when it cannot be moved now, or is at the level already.
  static _HeldLevel? press(
    Object button,
    MixerController controller,
    ButtonAction action,
  ) {
    if (!_ButtonNow.of(controller, action).holds) return null;
    final level = controller.buttonLevel(action).$1;
    if (level == null) return null;
    final held = _HeldLevel._(button, controller, action, level);
    if (level.isAt(action.level!)) {
      // Another button can hold it there. It stays until both are let go.
      final first = _all.where(held._holdsWith).firstOrNull;
      if (first == null) return null;
      held._before = first._before;
    } else {
      controller.store.asOneChange(button, () => level.setDb(action.level!));
      final shown = level.now;
      if (shown.isFinite) held._shown = shown;
    }
    controller.store.forgetLetGo(_controlOf(action));
    _all.add(held);
    if (held._ofMix) controller.store.beforeMixChange.add(held._leaveMix);
    return held;
  }

  /// Whether [other] is still held and keeps the fader at the same level.
  bool _holdsWith(_HeldLevel other) =>
      !identical(other, this) &&
      other._patience == null &&
      other._session == _session &&
      other.action.sameControl(action) &&
      ButtonLevel.same(other._sent, _sent);

  @override
  void release() {
    if (_done || _patience != null) return;
    if (_all.any(_holdsWith)) return _finish();
    _patience = Timer(const Duration(seconds: 3), _giveUp);
    _changes.addListener(_back);
    _back();
  }

  void _leaveMix() {
    release();
    if (!_done) _giveUp();
  }

  void _back() {
    if (_done) return;
    if (controller.store.connectionEpoch != _session) return _giveUp();
    final level = controller.buttonLevel(action).$1;
    if (level == null || !level.ready || !level.now.isFinite) return;
    final now = level.now;
    final arrived = ButtonLevel.same(now, _sent);
    if (!arrived && !ButtonLevel.same(now, _shown)) {
      // Another button that is still held took it from here, and goes back to
      // where this one found it. That one can hold it at the same level.
      final next = _all.where(
        (other) =>
            !identical(other, this) &&
            other.action.sameControl(action) &&
            (ButtonLevel.same(other._before, _shown) ||
                ButtonLevel.same(other._before, _sent)),
      );
      if (next.isNotEmpty) {
        for (final other in next) {
          other._before = _before;
        }
        return _finish();
      }
    }
    if (!arrived && ButtonLevel.same(now, _before)) {
      // The mixer can report the change after the finger is up.
      return;
    }
    _finish();
    if (arrived || ButtonLevel.same(now, _shown)) {
      controller.store.asOneChange(button, () => level.move(_before));
      _follow();
    }
  }

  void _giveUp() {
    if (_done) return;
    _finish();
    if (!_answers(controller, _session)) return _follow();
    final now = controller.buttonLevel(action).$1?.now ?? double.nan;
    if (ButtonLevel.same(now, _before)) return;
    controller.store.showControlNotice(_notice);
  }

  String get _notice =>
      'Check the level of ${action.name}. It may still be at '
      '${buttonLevelText(action)}.';

  void _follow() => controller.store.followLetGo(
    _controlOf(action),
    notice: _notice,
    still: () {
      if (!controller.connected) return null;
      final level = controller.buttonLevel(action).$1;
      if (level == null || !level.ready || !level.now.isFinite) return null;
      final now = level.now;
      return !ButtonLevel.same(now, _before) &&
          (ButtonLevel.same(now, _sent) || ButtonLevel.same(now, _shown));
    },
    waiting: () => controller.buttonLevel(action).$1?.confirmed == false,
  );

  void _finish() {
    _done = true;
    _patience?.cancel();
    _changes.removeListener(_back);
    controller.store.beforeMixChange.remove(_leaveMix);
    _all.remove(this);
  }
}

/// The same for what has an on and an off.
class _Held implements _Holding {
  /// In the order in which they were pressed.
  static final _all = <_Held>{};

  final Object button;
  final MixerController controller;
  final ButtonAction action;
  final bool to;

  /// What it goes back to.
  bool _before;

  /// A mute belongs to the mix it was made in, so it ends with that mix.
  final bool _ofMix;
  final Object _session;
  final String _mix;
  final Listenable _changes;
  Timer? _patience;
  bool _done = false;

  _Held._(this.button, this.controller, this.action, this.to, this._before)
    : _ofMix = action.kind == ButtonKind.mute,
      _session = controller.store.connectionEpoch,
      _mix = controller.store.mixerFaderDestination,
      _changes = _ButtonNow.changes(controller, action) {
    controller.store.forgetLetGo(_controlOf(action));
    if (_ofMix) controller.store.beforeMixChange.add(_leaveMix);
    _all.add(this);
  }

  /// Null when it is so already, unless another button holds it so.
  static _Held? press(
    Object button,
    MixerController controller,
    ButtonAction action, {
    required bool now,
    required bool to,
  }) {
    if (now != to) return _Held._(button, controller, action, to, now);
    final session = controller.store.connectionEpoch;
    final first = _all
        .where((held) => held._holds(action, session) && held.to == to)
        .firstOrNull;
    return first == null
        ? null
        : _Held._(button, controller, action, to, first._before);
  }

  /// Whether it is still pressed and holds the control of [other].
  bool _holds(ButtonAction other, Object session) =>
      _patience == null && _session == session && action.sameControl(other);

  @override
  void release() {
    if (_done || _patience != null) return;
    // Another button that is still held keeps it, and the last one brings it
    // back to where the first one found it.
    final held = _all.where((held) => held._holds(action, _session)).toList();
    final at = held.indexOf(this);
    if (at > 0 && held[at - 1].to == to) return _finish();
    if (at + 1 < held.length) {
      held[at + 1]._before = _before;
      return _finish();
    }
    if (_before == to) return _finish();
    _patience = Timer(const Duration(seconds: 3), _giveUp);
    _changes.addListener(_back);
    _back();
  }

  void _leaveMix() {
    release();
    if (!_done) _giveUp();
  }

  /// The mixer can report the first change after the finger is up.
  void _back() {
    if (_done) return;
    // Another connection has values of its own, so nothing is sent to it.
    if (controller.store.connectionEpoch != _session) return _giveUp();
    final now = _ButtonNow.of(controller, action);
    if (!now.holds || now.on != to) return;
    _finish();
    controller.store.asOneChange(button, () => now.act?.call());
    _follow();
  }

  void _giveUp() {
    if (_done) return;
    _finish();
    if (!_answers(controller, _session)) return _follow();
    if (_ButtonNow.of(controller, action).on == !to) return;
    controller.store.showControlNotice(_notice);
  }

  void _follow() => controller.store.followLetGo(
    _controlOf(action),
    notice: _notice,
    still: () {
      if (_ofMix && controller.store.mixerFaderDestination != _mix) return null;
      final now = _ButtonNow.of(controller, action);
      // A mute has no value until it is read. The others say why not.
      if (now.on == null || !_ofMix && now.reason != null) return null;
      return now.on == to;
    },
    waiting: () => !_ButtonNow.of(controller, action).confirmed,
  );

  String get _notice {
    final name = action.kind == ButtonKind.muteGroup
        ? 'Mute group ${action.name}'
        : action.kind == ButtonKind.effect
        ? action.name
        : '${action.name} ${action.kind.label.toLowerCase()}';
    return 'Check $name. It may still be ${to ? 'on' : 'off'}.';
  }

  void _finish() {
    _done = true;
    _patience?.cancel();
    _changes.removeListener(_back);
    controller.store.beforeMixChange.remove(_leaveMix);
    _all.remove(this);
  }
}

/// A button someone added. In an edit a tap goes to [onEdit].
class CustomButtonKey extends StatefulWidget {
  final MixerController controller;
  final CustomButton button;
  final ValueChanged<BuildContext>? onEdit;

  /// Opens the editor at it. Holding the button does it, unless it acts while
  /// it is held, and so does the second mouse button.
  final VoidCallback? onHold;
  final double height;

  /// For one that is larger than a new one.
  final ButtonFit? fit;
  const CustomButtonKey({
    super.key,
    required this.controller,
    required this.button,
    this.onEdit,
    this.onHold,
    this.fit,
    this.height = CustomButtonMetrics.face,
  });

  @override
  State<CustomButtonKey> createState() => _CustomButtonKeyState();
}

class _CustomButtonKeyState extends State<CustomButtonKey>
    with WidgetsBindingObserver {
  final _held = <_Holding>[];

  /// Held by a key. The key can come up in another window, unseen here.
  bool _byKey = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) return;
    if (_held.isEmpty) return;
    if (!_byKey && state == AppLifecycleState.inactive) return;
    _release();
    // The app can stop before the next turn of the writes.
    if (state != AppLifecycleState.inactive) {
      widget.controller.store.sendWaitingEdits();
    }
  }

  ButtonAction get _action => widget.button.action;
  _ButtonNow get _now => _ButtonNow.of(widget.controller, _action);

  void _say(String message) => showConsoleNotice(
    context,
    ConsoleNotice(message, icon: Icons.block, problem: true),
  );

  /// Its place stays, so nothing around it moves.
  Widget get _emptyPlace {
    // The finger cannot be seen to leave a button that is gone.
    if (_held.isNotEmpty) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _release());
    }
    return SizedBox(height: math.max(AppDesign.touchTarget, widget.height));
  }

  bool get _hides => widget.onEdit == null && !widget.controller.edit.active;

  /// The step that is running.
  int? _step;

  Future<void> _run() async {
    final store = widget.controller.store;
    // Pressed again, a level on its way stays where it is.
    var stopped = false;
    for (final step in widget.button.actions) {
      if (step.fade != null && store.stopLevelFade(step)) stopped = true;
    }
    if (!stopped) await store.asOneChange(this, _go);
  }

  Future<void> _go() async {
    if (widget.button.many) return _runSteps();
    final now = _now;
    if (now.reason case final reason?) return _say(reason);
    // A fade goes on when the page of this button closes.
    final screen = _action.fade == null
        ? context
        : ModalRoute.of(context)?.subtreeContext ?? context;
    if (now.review case final review?) {
      if (!await _confirm(context, _action, review)) return;
      // What a recall did is told where the scenes are.
      if (_action.kind != ButtonKind.recorder) return;
    }
    final error = await (now.review != null ? now.result : now.act)?.call();
    if (error == null || error == levelFadeStopped || error == levelFadeMoved) {
      return;
    }
    if (screen.mounted) {
      showConsoleNotice(
        screen,
        ConsoleNotice(error, icon: Icons.block, problem: true),
      );
    }
  }

  /// Every step waits for the one before. The first that cannot be done ends
  /// it, so nothing later acts on something else than was meant.
  Future<void> _runSteps() async {
    if (_step != null) return;
    if (widget.button.switches) return _switchAll();
    final controller = widget.controller, steps = widget.button.steps;
    final epoch = controller.store.connectionEpoch;
    // A page step can take this button away while it runs.
    final screen = ModalRoute.of(context)?.subtreeContext ?? context;
    try {
      await _doSteps(controller, steps, epoch, screen);
    } finally {
      if (mounted) {
        setState(() => _step = null);
      } else {
        _step = null;
      }
    }
  }

  /// All of it goes off when everything is on, and on otherwise. What cannot
  /// be used now stays out of it and is told.
  Future<void> _switchAll() async {
    final controller = widget.controller;
    final all = _AllNow(controller, widget.button.actions);
    if (all.usable.isEmpty) return _say(all.reason);
    final screen = ModalRoute.of(context)?.subtreeContext ?? context;
    final to = !all.on;
    setState(() => _step = -1);
    try {
      final asks = [
        for (final step in all.usable)
          if (_ButtonNow.of(controller, step).review != null) step,
      ];
      final problems = await Future.wait([
        for (final step in all.usable)
          if (!asks.contains(step))
            _doStep(
              controller,
              step.withTo(to),
              screen,
            ).then((problem) => (step, problem)),
      ]);
      final epoch = controller.store.connectionEpoch;
      for (final step in asks) {
        if (!screen.mounted) break;
        final problem =
            controller.store.connectionEpoch != epoch || controller.edit.active
            ? 'Mixer or layout changed'
            : await _doStep(controller, step.withTo(to), screen);
        problems.add((step, problem));
        if (problem != null) break;
      }
      final failed = [
        for (final (step, problem) in problems)
          if (problem != null) '${buttonActionLabel(step)}. $problem',
        ...all.left,
      ];
      if (failed.isEmpty || !screen.mounted) return;
      showConsoleNotice(
        screen,
        ConsoleNotice(
          [
            'Not switched: ${failed.first}',
            if (failed.length > 1) '${failed.length - 1} more',
          ].join(', '),
          icon: Icons.block,
          problem: true,
        ),
      );
    } finally {
      _step = null;
      if (mounted) setState(() {});
    }
  }

  Future<void> _doSteps(
    MixerController controller,
    List<ButtonAction> steps,
    Object epoch,
    BuildContext screen,
  ) async {
    for (final (at, step) in steps.indexed) {
      if (mounted) setState(() => _step = at);
      final problem =
          controller.store.connectionEpoch != epoch || controller.edit.active
          ? 'Mixer or layout changed'
          : await _doStep(controller, step, screen);
      if (problem == null) continue;
      if (problem == levelFadeStopped) break;
      final message =
          'Stopped at step ${at + 1} of ${steps.length}, '
          '${buttonActionLabel(step)}. $problem';
      if (screen.mounted) {
        showConsoleNotice(
          screen,
          ConsoleNotice(message, icon: Icons.block, problem: true),
        );
      }
      break;
    }
  }

  static Future<String?> _doStep(
    MixerController controller,
    ButtonAction step,
    BuildContext screen,
  ) async {
    _ButtonNow read() => _ButtonNow.of(controller, step);
    final now = read();
    if (now.reason case final reason?) return reason;
    final opens = step.kind == ButtonKind.page || step.kind == ButtonKind.mix;
    final to = opens || step.kind == ButtonKind.level ? true : step.to;
    final recorder = step.kind == ButtonKind.recorder;
    if (to != null && now.on == null) return 'Its state is not known';
    if (to != null && now.on == to && now.confirmed) return null;
    if (to != null && now.on == to) {
      // Asked for just now. Only the answer is missing.
    } else if (now.review case final review?) {
      if (!screen.mounted || !await _confirm(screen, step, review)) {
        return 'Not confirmed';
      }
      if (await now.result?.call() case final error?) return error;
    } else if (await now.act?.call() case final error?) {
      return error;
    }
    if (to == null) return null;
    if (step.kind == ButtonKind.level &&
        controller.buttonLevel(step).$1?.mayReach(step.level!) == false) {
      return 'Limited on this device';
    }
    // The next step can depend on this one.
    var asked = false;
    for (var waited = 0; waited < 30; waited++) {
      final now = read();
      if (!controller.connected && !recorder) return 'Mixer disconnected';
      if (now.confirmed && now.on == to) return null;
      if (now.confirmed && asked) return 'The mixer did not accept it';
      asked = asked || !now.confirmed;
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    return recorder
        ? 'The recorder did not answer'
        : 'The mixer did not answer';
  }

  /// [small], or larger where the button is.
  Widget _face(
    Widget small, {
    required List<String> names,
    List<String> lines = const [],
    required Widget Function(ButtonSize size) picture,
  }) => switch (widget.fit) {
    final fit? => ButtonFace(
      fit: fit,
      height: widget.height,
      names: names,
      lines: lines,
      picture: picture,
      // Those of several steps, without a line of their own.
      pictured: lines.isEmpty,
      small: small,
    ),
    null => small,
  };

  Widget _buildSteps(BuildContext context) {
    final p = ConsolePalette.of(context);
    final button = widget.button, edit = widget.onEdit, steps = button.steps;
    if (button.switches) return _buildSwitch(context);
    return ListenableBuilder(
      listenable: Listenable.merge([
        for (final step in steps) _ButtonNow.shown(widget.controller, step),
      ]),
      builder: (context, _) {
        final reasons = [
          for (final step in steps)
            _ButtonNow.of(widget.controller, step).reason,
        ];
        if (_hides && isButtonGone(widget.controller, button)) {
          return _emptyPlace;
        }
        // Held, the steps do not wait for each other.
        final hold = button.hold;
        final off =
            edit == null &&
            (hold
                ? reasons.every((reason) => reason != null)
                : reasons.first != null);
        final running = _step;
        final on = hold
            ? steps.every(
                (step) =>
                    _ButtonNow.of(widget.controller, step).on ==
                    (step.to ?? true),
              )
            : running != null;
        final spoken = [
          button.title,
          '${steps.length} steps',
          if (hold) 'while held',
          if (off) reasons.first!,
        ].join(', ');
        final names = [if (hold) 'Hold · ${button.title}', button.title];
        final key = Opacity(
          opacity: off ? p.dimmed(.6) : 1,
          child: ConsoleKey(
            label: button.title,
            semanticLabel: spoken,
            on: on,
            foreground: off ? p.disabledText : null,
            height: widget.height,
            expand: true,
            horizontalPadding: AppDesign.spaceSm,
            onPressed: edit != null ? () => edit(context) : _run,
            glyph: _face(
              Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  ButtonStepIcons(widget.controller, steps, at: running),
                  ConsoleFitText(
                    names,
                    leastSize: AppDesign.microText,
                    style: AppDesign.text(
                      size: AppDesign.body,
                      weight: FontWeight.w600,
                      height: AppDesign.lineHeight,
                    ),
                  ),
                ],
              ),
              names: names,
              picture: (size) => ButtonStepIcons(
                widget.controller,
                steps,
                at: running,
                size: size.icon,
                count: size.line,
              ),
            ),
          ),
        );
        return hold && edit == null ? _holdable(key, spoken, on: on) : key;
      },
    );
  }

  /// A button of several steps that switches to and fro.
  Widget _buildSwitch(BuildContext context) {
    final p = ConsolePalette.of(context);
    final button = widget.button, edit = widget.onEdit;
    final controller = widget.controller;
    return ListenableBuilder(
      listenable: Listenable.merge([
        for (final step in button.actions) _ButtonNow.shown(controller, step),
      ]),
      builder: (context, _) {
        final all = _AllNow(controller, button.actions);
        if (_hides && isButtonGone(controller, button)) return _emptyPlace;
        final off = all.usable.isEmpty && edit == null;
        final hold = button.hold;
        final spoken = [
          button.title,
          '${button.actions.length} steps',
          if (all.partly) '${all.lit} of ${all.usable.length} on',
          if (hold) 'while held',
          if (off) all.reason,
        ].join(', ');
        final color = off ? p.disabledText : null;
        final names = [if (hold) 'Hold · ${button.title}', button.title];
        Widget picture([ButtonSize size = ButtonSize.normal]) => all.partly
            ? Row(
                mainAxisSize: MainAxisSize.min,
                spacing: AppDesign.spaceXs,
                children: [
                  Icon(
                    buttonActionIcon(controller, button.action),
                    size: size.icon,
                    color: RubberKeySkin.resolve(p, tone: all.tone, on: true).fill,
                  ),
                  Text(
                    '${all.lit}/${all.usable.length}',
                    style: size.line.copyWith(fontWeight: FontWeight.w600),
                  ),
                ],
              )
            : ButtonStepIcons(
                controller,
                button.actions,
                size: size.icon,
                count: size.line,
              );
        final key = Opacity(
          opacity: off ? p.dimmed(.6) : 1,
          child: ConsoleKey(
            label: button.title,
            semanticLabel: spoken,
            on: all.on,
            toggle: true,
            tone: all.tone,
            foreground: color,
            height: widget.height,
            expand: true,
            horizontalPadding: AppDesign.spaceSm,
            onPressed: edit != null ? () => edit(context) : _run,
            glyph: _face(
              Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  SizedBox(height: AppDesign.spaceLg, child: picture()),
                  ConsoleFitText(
                    names,
                    leastSize: AppDesign.microText,
                    style: AppDesign.text(
                      size: AppDesign.body,
                      weight: FontWeight.w600,
                      height: AppDesign.lineHeight,
                    ),
                  ),
                ],
              ),
              names: names,
              picture: picture,
            ),
          ),
        );
        if (!hold || edit != null) return key;
        return _holdable(key, spoken, on: all.on);
      },
    );
  }

  void _press() {
    // A second key or finger does not switch back what the first one holds.
    if (_held.isNotEmpty) return;
    final controller = widget.controller;
    if (widget.button.many) {
      if (_step != null) return;
      if (!widget.button.switches) return _holdSteps();
      final all = _AllNow(controller, widget.button.actions);
      // One that asks first cannot last as long as a finger.
      if (all.usable.isEmpty ||
          all.usable.any((step) => !_ButtonNow.of(controller, step).holds)) {
        return unawaited(_run());
      }
      final to = !all.on;
      for (final step in all.usable) {
        // Read again for each, as two of them can be linked.
        final now = _ButtonNow.of(controller, step);
        if (now.on case final on?) _holdSwitch(step, now, on: on, to: to);
      }
      return;
    }
    if (_action.kind == ButtonKind.level) {
      if (_tooHigh(_action)) return _say('$_overLimit.');
      final held = _HeldLevel.press(this, controller, _action);
      // Otherwise it tells why not.
      held == null ? unawaited(_run()) : _held.add(held);
      return;
    }
    final now = _now;
    if (now.holds) {
      return _holdSwitch(_action, now, on: now.on!, to: !now.on!);
    }
    unawaited(_run());
  }

  void _holdSwitch(
    ButtonAction action,
    _ButtonNow now, {
    required bool on,
    required bool to,
  }) {
    final controller = widget.controller;
    final held = _Held.press(this, controller, action, now: on, to: to);
    if (held != null) _held.add(held);
    if (on != to) {
      unawaited(controller.store.asOneChange(this, () => _act(now)));
    }
  }

  static const _overLimit = 'The level is over the limit of this device';

  /// Held, the level could not come back.
  bool _tooHigh(ButtonAction action) {
    final level = widget.controller.buttonLevel(action).$1;
    return level != null &&
        level.ready &&
        level.now.isFinite &&
        !level.isAt(action.level!) &&
        !level.mayReturn;
  }

  /// Steps with a level among them. What cannot be used now stays out of it
  /// and is told.
  void _holdSteps() {
    final controller = widget.controller;
    final left = <String>[];
    for (final step in widget.button.steps) {
      final now = _ButtonNow.of(controller, step);
      if (now.gone) continue;
      if (!now.holds) {
        left.add('${buttonActionLabel(step)}. ${now.reason ?? 'Cannot be held'}');
      } else if (step.kind == ButtonKind.level && _tooHigh(step)) {
        left.add('${buttonActionLabel(step)}. $_overLimit');
      } else if (step.kind == ButtonKind.level) {
        final held = _HeldLevel.press(this, controller, step);
        if (held != null) _held.add(held);
      } else {
        _holdSwitch(step, now, on: now.on!, to: step.to!);
      }
    }
    if (left.isNotEmpty) {
      _say(
        [
          'Not switched: ${left.first}',
          if (left.length > 1) '${left.length - 1} more',
        ].join(', '),
      );
    }
  }

  void _pressKey() {
    if (_held.isNotEmpty) return;
    _press();
    _byKey = _held.isNotEmpty;
  }

  /// For a screen reader, which cannot hold: once is held, once more is let go.
  void _tapHeld() {
    if (widget.button.actions.every((action) => action.kind.switches)) {
      unawaited(_run());
      return;
    }
    _held.isEmpty ? _press() : _release();
  }

  Future<void> _act(_ButtonNow now) async {
    final error = await now.act?.call();
    if (error != null && mounted) _say(error);
  }

  void _release() {
    _byKey = false;
    for (final held in _held) {
      held.release();
    }
    _held.clear();
  }

  @override
  void didUpdateWidget(CustomButtonKey old) {
    super.didUpdateWidget(old);
    if (old.button != widget.button || widget.onEdit != null) _release();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _release();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final onHold = widget.onHold, button = widget.button;
    if (onHold == null) return _button(context);
    return HoldToEdit(
      controller: widget.controller,
      onEdit: onHold,
      held:
          !button.hold ||
          !(button.many ? button.switches : _action.kind.switches),
      clicked: true,
      child: _button(context),
    );
  }

  Widget _button(BuildContext context) => widget.button.many
      ? _buildSteps(context)
      : ListenableBuilder(
          listenable: _ButtonNow.shown(widget.controller, _action),
          builder: (context, _) {
            final now = _now;
            if (now.gone && _hides) return _emptyPlace;
            final hold = widget.button.hold && _action.kind.holds;
            final kind = now.label ?? _action.kind.label;
            final verb = [
              [if (hold) 'Hold', kind, ?now.mix].join(' · '),
              if (now.mix case final mix?) '$kind · $mix',
              if (hold) 'Hold · $kind',
              kind,
            ];
            final p = ConsolePalette.of(context);
            final edit = widget.onEdit;
            final off = now.reason != null && edit == null;
            final spoken = [
              if (_action.kind == ButtonKind.sceneStep)
                [now.name, ?now.place].join(' ')
              else
                '${_action.kind.label} ${now.name}',
              if (_action.kind == ButtonKind.level) buttonLevelText(_action),
              ?now.mix,
              if (hold) 'while held',
              if (edit == null) ?now.reason,
            ].join(', ');
            Widget line(List<String> forms, double size, FontWeight weight) =>
                ConsoleFitText(
                  forms,
                  leastSize: AppDesign.microText,
                  style: AppDesign.text(
                    size: size,
                    weight: weight,
                    height: AppDesign.lineHeight,
                  ),
                );
            final key = ConsoleKey(
              label: now.name,
              semanticLabel: spoken,
              on: now.on ?? false,
              outlined: const {
                ButtonKind.page,
                ButtonKind.mix,
                ButtonKind.level,
              }.contains(_action.kind),
              toggle: _action.sides,
              tone: switch (_action.kind) {
                ButtonKind.mute || ButtonKind.muteGroup => ConsoleKeyTone.mute,
                ButtonKind.solo => ConsoleKeyTone.solo,
                ButtonKind.recorder when _action.target == recorderRecord =>
                  ConsoleKeyTone.danger,
                _ when now.mutes => ConsoleKeyTone.mute,
                _ => ConsoleKeyTone.accent,
              },
              foreground: off ? p.disabledText : null,
              height: widget.height,
              expand: true,
              horizontalPadding: AppDesign.spaceSm,
              onPressed: edit != null ? () => edit(context) : _run,
              glyph: _face(
                Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    line(verb, AppDesign.minorText, FontWeight.w500),
                    line(
                      [now.place ?? now.name],
                      AppDesign.body,
                      FontWeight.w600,
                    ),
                  ],
                ),
                names: [now.place ?? now.name],
                lines: verb,
                picture: (size) => Icon(
                  buttonActionIcon(widget.controller, _action),
                  size: size.icon,
                ),
              ),
            );
            final faded = Opacity(opacity: off ? p.dimmed(.6) : 1, child: key);
            if (!hold || edit != null) return faded;
            return _holdable(faded, spoken, on: now.on ?? false);
          },
        );

  /// Acts for as long as it is held.
  Widget _holdable(Widget key, String spoken, {required bool on}) =>
    Semantics(
      button: true,
      toggled: on,
      label: spoken,
      onTap: _tapHeld,
      excludeSemantics: true,
      child: ConsoleFocus(onPress: _pressKey, onRelease: _release, child: RawGestureDetector(
        behavior: HitTestBehavior.opaque,
        excludeFromSemantics: true,
        gestures: {
          // Long enough to tell it from a scroll, and then it stays held
          // however the finger moves.
          LongPressGestureRecognizer:
              GestureRecognizerFactoryWithHandlers<
                LongPressGestureRecognizer
              >(
                () => LongPressGestureRecognizer(duration: _holdDelay),
                (recognizer) => recognizer
                  ..onLongPress = _press
                  ..onLongPressUp = _release
                  ..onLongPressCancel = _release,
              ),
          // Shorter than that is a short hold, not nothing.
          TapGestureRecognizer:
              GestureRecognizerFactoryWithHandlers<TapGestureRecognizer>(
                TapGestureRecognizer.new,
                (recognizer) => recognizer.onTap = () {
                  _press();
                  _release();
                },
              ),
        },
        child: ExcludeFocus(child: IgnorePointer(child: key)),
      ),),
    );

  static const _holdDelay = Duration(milliseconds: 80);
}

/// What has to fit on [button]. What changes while the page is open does not
/// count, so the page keeps its look during a show.
ButtonWords buttonWords(MixerController controller, CustomButton button) {
  if (button.many) {
    return (name: button.title, line: null, picture: true);
  }
  final action = button.action, now = _ButtonNow.of(controller, action);
  final changes =
      action.kind == ButtonKind.sceneStep || action.kind == ButtonKind.undo;
  return (
    name: changes ? action.name : now.place ?? now.name,
    line: now.label ?? action.kind.label,
    picture: false,
  );
}

/// What a step does, in words.
String buttonActionLabel(ButtonAction action) => [
  // Its name already says what it does.
  if (action.kind != ButtonKind.sceneStep && action.kind != ButtonKind.recorder)
    action.kind.label,
  action.name,
  if (action.kind == ButtonKind.level) buttonLevelText(action),
  if (action.to case final to?) to ? 'on' : 'off',
].join(' ');

/// The level that [action] sets.
String buttonLevelText(ButtonAction action) =>
    '${fmtDb(dbToPos(action.level!))} dB';

IconData buttonActionIcon(
  MixerController controller,
  ButtonAction action,
) => switch (action.kind) {
  ButtonKind.effect
      when controller.buttonTargets?.targets.any(
            (t) => t.kind == action.kind && t.key == action.target && t.mutes,
          ) ==
          true =>
    _muteIcon(action),
  ButtonKind.mute || ButtonKind.muteGroup => _muteIcon(action),
  ButtonKind.solo =>
    action.to == false ? Icons.headset_off_outlined : Icons.headset_outlined,
  ButtonKind.effect =>
    action.to == false ? Icons.power_off_outlined : Icons.power_settings_new,
  ButtonKind.level => Icons.tune,
  ButtonKind.recorder => switch (action.target) {
    recorderRecord =>
      action.to == false ? Icons.stop : Icons.fiber_manual_record,
    recorderPlay => action.to == false ? Icons.pause : Icons.play_arrow,
    recorderStop => Icons.stop,
    recorderPrevious => Icons.skip_previous,
    recorderNext => Icons.skip_next,
    _ => Icons.outlined_flag,
  },
  ButtonKind.tap => Icons.av_timer,
  ButtonKind.page => Icons.layers_outlined,
  ButtonKind.mix => Icons.call_split,
  ButtonKind.scene || ButtonKind.snapshot => Icons.bookmarks_outlined,
  ButtonKind.sceneStep =>
    action.target == stepPrevious ? Icons.skip_previous : Icons.skip_next,
  ButtonKind.undo => Icons.undo,
};

IconData _muteIcon(ButtonAction action) =>
    action.to == false ? Icons.volume_up_outlined : Icons.volume_off_outlined;

/// The steps of a button as pictures, in order. The one at [at] is running.
class ButtonStepIcons extends StatelessWidget {
  final MixerController controller;
  final List<ButtonAction> steps;
  final int? at;
  final double size;

  /// Of the number of those that have no room.
  final TextStyle? count;
  const ButtonStepIcons(
    this.controller,
    this.steps, {
    super.key,
    this.at,
    this.size = AppDesign.spaceLg,
    this.count,
  });

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final room = (box.maxWidth / (size + AppDesign.spaceXs)).floor();
      final shown = steps.length <= room ? steps.length : room - 1;
      // The running one is always among them.
      final from = at == null || at! < shown ? 0 : at! - shown + 1;
      return Row(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          for (var i = from; i < from + shown; i++)
            Opacity(
              opacity: at == null || at == i ? 1 : .4,
              child: SizedBox(
                width: size + AppDesign.spaceXs,
                child: Icon(buttonActionIcon(controller, steps[i]), size: size),
              ),
            ),
          if (shown < steps.length)
            SizedBox(
              width: size + AppDesign.spaceXs,
              child: ConsoleFitText([
                '+${steps.length - shown}',
              ], style: count ?? AppDesign.text(size: AppDesign.minorText)),
            ),
        ],
      );
    },
  );
}

abstract final class CustomButtonMetrics {
  static const face = AppDesign.touchTarget - AppDesign.spaceXs;

  /// The row of a page, below the toolbar.
  static const rowHeight = AppDesign.touchTarget + AppDesign.spaceSm;

  /// One button in that row, and the column that takes its place on a phone on
  /// its side.
  static const width = AppDesign.touchTarget * 2;
  static const columnWidth = AppDesign.touchTarget * 1.75;
}

typedef PlacedButton = ({ButtonPlace place, CustomButton button});

/// The buttons of the open page, in a row or in a column.
class CustomButtonStrip extends StatelessWidget {
  final MixerController controller;
  final List<PlacedButton> buttons;
  final Axis axis;

  /// Shows where the next button goes.
  final bool landing;
  const CustomButtonStrip({
    super.key,
    this.landing = false,
    required this.controller,
    required this.buttons,
    this.axis = Axis.horizontal,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final across = axis == Axis.horizontal;
    final edit = controller.edit;
    return Container(
      height: across ? CustomButtonMetrics.rowHeight : null,
      width: across ? null : CustomButtonMetrics.columnWidth,
      decoration: BoxDecoration(
        color: p.processingPanel,
        border: Border(
          bottom: across ? BorderSide(color: p.panelLine) : BorderSide.none,
        ),
      ),
      child: ListView.separated(
        key: PageStorageKey(('custom-buttons', axis)),
        primary: false,
        scrollDirection: axis,
        padding: const EdgeInsets.all(AppDesign.spaceXs),
        itemCount: buttons.length + (landing ? 1 : 0),
        separatorBuilder: (_, _) =>
            const SizedBox.square(dimension: AppDesign.spaceXs),
        itemBuilder: (_, index) {
          final width = across ? CustomButtonMetrics.width : null;
          final height = across ? null : AppDesign.touchTarget;
          if (index == buttons.length) {
            return SizedBox(
              width: width,
              height: height,
              child: const EmptySlot(),
            );
          }
          final (:place, :button) = buttons[index];
          return SizedBox(
            width: width,
            height: height,
            child: CustomButtonKey(
              key: ValueKey(button.id),
              controller: controller,
              button: button,
              onHold: () => edit.beginAtButton(button.id),
              onEdit: !edit.active || edit.pointing
                  ? null
                  : (anchor) =>
                        showButtonOptions(anchor, controller, place, button),
            ),
          );
        },
      ),
    );
  }
}

/// The button of a strip. In an edit an empty place shows that one fits.
class StripButtonCell extends StatelessWidget {
  final MixerController controller;
  final MixerChannel channel;
  final bool editing;
  const StripButtonCell({
    super.key,
    required this.controller,
    required this.channel,
    required this.editing,
  });

  @override
  Widget build(BuildContext context) {
    final button = controller.activeLayer.buttons[channel.key]?.firstOrNull;
    if (button != null) {
      return CustomButtonKey(
        key: ValueKey(button.id),
        controller: controller,
        button: button,
        onHold: () => controller.edit.beginAtButton(button.id),
      );
    }
    return editing
        ? Icon(
            Icons.add,
            size: AppDesign.iconSize,
            color: ConsolePalette.of(context).mutedText,
          )
        : const SizedBox.shrink();
  }
}

/// What can be changed about a button.
Future<void> showButtonOptions(
  BuildContext anchor,
  MixerController controller,
  ButtonPlace place,
  CustomButton button,
) async {
  final edit = controller.edit;
  final order = edit.buttonsAt(place);
  final index = order.indexWhere((other) => other.id == button.id);
  PopupMenuItem<VoidCallback> item(
    String label,
    VoidCallback action, {
    bool? on,
  }) => PopupMenuItem(
    value: action,
    child: Row(
      children: [
        Expanded(child: Text(label)),
        if (on == true) const Icon(Icons.check),
      ],
    ),
  );
  final action = await showAnchoredMenu<VoidCallback>(anchor, [
    if (button.many) ...[
      item(
        'Steps',
        () => unawaited(showButtonSteps(anchor, controller, place, button.id)),
      ),
      item(
        'Name',
        () => unawaited(_nameButton(anchor, controller, place, button)),
      ),
    ],
    if (button.actions.length < CustomButton.mostSteps)
      item('Add a step', () => edit.point(place, replaces: button, adds: true)),
    if (button.actions.every((action) => action.kind.switches)) ...[
      item(
        'Switch',
        () => edit.switchButton(place, button, null),
        on: button.switches && !button.hold,
      ),
      item(
        'Only while held',
        () => edit.switchButton(place, button, null, hold: true),
        on: button.hold,
      ),
      if (button.many)
        for (final (label, to) in const [
          ('Always on', true),
          ('Always off', false),
        ])
          item(
            label,
            () => edit.switchButton(place, button, to),
            on: button.steps.every((step) => step.to == to),
          ),
    ] else if (button.actions.every((action) => action.kind.holds))
      item(
        'Only while held',
        () => edit.changeButton(
          place,
          button.id,
          (other) => other.copyWith(hold: !button.hold),
        ),
        on: button.hold,
      ),
    if (!button.many && _offersFade(controller, button, button.action))
      item(
        _fadeLabel(button.action),
        () => unawaited(
          _chooseFade(
            anchor,
            controller,
            button.action,
            (action) => edit.changeButton(
              place,
              button.id,
              (other) => other.copyWith(actions: [action]),
            ),
          ),
        ),
      ),
    if (!button.many && button.action.kind.recalls)
      item(
        'Ask first',
        () => edit.changeButton(
          place,
          button.id,
          (other) => other.copyWith(
            actions: [button.action.withAsk(!button.action.ask)],
          ),
        ),
        on: button.action.ask,
      ),
    if (!button.many) item('Change', () => edit.point(place, replaces: button)),
    if (index > 0)
      item('Move back', () => edit.sortButton(place, button.id, index - 1)),
    if (index >= 0 && index + 1 < order.length)
      item('Move forward', () => edit.sortButton(place, button.id, index + 1)),
    if (place.sidebar || place.strip == pageButtons)
      item(
        place.sidebar ? 'Move to this page' : 'Move to the sidebar',
        () => edit.moveButton(place, button),
      ),
    item('Remove', () => edit.removeButton(place, button)),
  ]);
  if (edit.active) action?.call();
}

bool _offersFade(
  MixerController controller,
  CustomButton button,
  ButtonAction action,
) =>
    action.kind == ButtonKind.level &&
    !button.hold &&
    controller.buttonLevel(action).$1?.fades == true;

String _fadeLabel(ButtonAction action) =>
    ['Fade', if (action.fade case final fade?) '$fade s'].join(' ');

/// How long the level of [action] takes.
Future<void> _chooseFade(
  BuildContext anchor,
  MixerController controller,
  ButtonAction action,
  ValueChanged<ButtonAction> put,
) async {
  final chosen = await showAnchoredMenu<int>(anchor, [
    for (final seconds in const [0, ...ButtonAction.fades])
      PopupMenuItem(
        value: seconds,
        child: Row(
          children: [
            Expanded(child: Text(seconds == 0 ? 'Off' : '$seconds s')),
            if (seconds == (action.fade ?? 0)) const Icon(Icons.check),
          ],
        ),
      ),
  ]);
  if (chosen == null || !controller.edit.active) return;
  put(action.withFade(chosen == 0 ? null : chosen));
}

Future<void> _nameButton(
  BuildContext context,
  MixerController controller,
  ButtonPlace place,
  CustomButton button,
) async {
  final name = await showConsoleNameDialog(
    context,
    title: 'Name this button',
    confirmLabel: 'Save',
    initialValue: button.title,
    fieldLabel: 'Name',
    maxLength: 24,
  );
  if (name == null || name.trim().isEmpty || !controller.edit.active) return;
  controller.edit.changeButton(
    place,
    button.id,
    (other) => other.copyWith(name: name.trim()),
  );
}

/// The steps of a button in order, to switch, move and remove.
Future<void> showButtonSteps(
  BuildContext anchor,
  MixerController controller,
  ButtonPlace place,
  String id,
) => showAnchoredPopover<void>(label: 'Button', 
  anchor,
  (_) => ListenableBuilder(
    listenable: controller,
    builder: (context, _) {
      final edit = controller.edit;
      final button = !edit.active
          ? null
          : edit.buttonsAt(place).where((other) => other.id == id).firstOrNull;
      if (button == null) {
        // Nothing is left to show, so the page under it takes taps again.
        final route = ModalRoute.of(context);
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (context.mounted && route?.isCurrent == true) {
            Navigator.pop(context);
          }
        });
        return const SizedBox.shrink();
      }
      final steps = button.steps;
      void put(List<ButtonAction> next) => edit.changeButton(
        place,
        id,
        // A single one switches to and fro again.
        (other) => other.copyWith(
          actions: next.length == 1
              ? [next.single.withTo(null)]
              : [
                  // Only a side that was chosen here is kept as a choice.
                  for (final step in next)
                    step.to == true && button.actions.contains(step.withTo(null))
                        ? step.withTo(null)
                        : step,
                ],
        ),
      );
      return SingleChildScrollView(
        padding: AppDesign.panelPadding,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            for (final (i, step) in steps.indexed)
              Row(
                children: [
                  SizedBox(
                    width: AppDesign.spaceXl,
                    child: ConsoleText(
                      '${i + 1}',
                      role: ConsoleTextRole.caption,
                      textAlign: TextAlign.center,
                    ),
                  ),
                  Icon(
                    buttonActionIcon(controller, step),
                    size: AppDesign.iconSize,
                  ),
                  const SizedBox(width: AppDesign.spaceSm),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        ConsoleText(
                          step.name,
                          weight: FontWeight.w600,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                        ConsoleText(
                          step.kind == ButtonKind.level
                              ? 'Level ${buttonLevelText(step)}'
                              : step.kind.label,
                          role: ConsoleTextRole.caption,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ],
                    ),
                  ),
                  if (step.to case final to?)
                    ConsoleKey(
                      label: to ? 'On' : 'Off',
                      semanticLabel: 'Switch ${step.name}',
                      toggle: true,
                      on: to,
                      width: AppDesign.touchTarget + AppDesign.spaceSm,
                      horizontalPadding: 0,
                      onPressed: () => put([...steps]..[i] = step.withTo(!to)),
                    ),
                  if (_offersFade(controller, button, step))
                    Builder(
                      builder: (anchor) => ConsoleKey(
                        label: _fadeLabel(step),
                        semanticLabel: '${_fadeLabel(step)}, ${step.name}',
                        on: step.fade != null,
                        horizontalPadding: AppDesign.spaceSm,
                        onPressed: () => unawaited(
                          _chooseFade(
                            anchor,
                            controller,
                            step,
                            (action) => put([...steps]..[i] = action),
                          ),
                        ),
                      ),
                    ),
                  if (step.kind.recalls)
                    ConsoleKey(
                      label: 'Ask first',
                      semanticLabel: 'Ask before ${step.name}',
                      toggle: true,
                      on: step.ask,
                      horizontalPadding: AppDesign.spaceSm,
                      onPressed: () =>
                          put([...steps]..[i] = step.withAsk(!step.ask)),
                    ),
                  ConsoleIconButton(
                    label: 'Move step ${i + 1} up',
                    onPressed: i == 0
                        ? null
                        : () => put(
                            [...steps]
                              ..removeAt(i)
                              ..insert(i - 1, step),
                          ),
                    child: const Icon(Icons.arrow_upward),
                  ),
                  ConsoleIconButton(
                    label: 'Remove step ${i + 1}',
                    onPressed: steps.length == 1
                        ? null
                        : () => put([...steps]..removeAt(i)),
                    child: const Icon(Icons.close),
                  ),
                ],
              ),
          ],
        ),
      );
    },
  ),
);

/// Whether there is nothing here for [button] to act on: this mixer or this mix
/// does not have it, or this device may not use it.
bool isButtonGone(MixerController controller, CustomButton button) =>
    button.switches || button.hold
    ? button.actions.every((step) => _ButtonNow.of(controller, step).gone)
    : _ButtonNow.of(controller, button.actions.first).gone;

/// Whether this mixer has something that [button] does.
bool hasButtonTarget(MixerController controller, CustomButton button) =>
    button.actions.any(
      (action) => switch (action.kind) {
        ButtonKind.mute ||
        ButtonKind.solo => controller.buttonStrip(action.target).$1 != null,
        ButtonKind.level => controller.buttonLevel(action).$1 != null,
        ButtonKind.muteGroup =>
          (int.tryParse(action.target) ?? -1) < controller.muteGroupCount,
        ButtonKind.page => controller.pages.any(
          (page) => page.key == action.target,
        ),
        ButtonKind.mix => controller.store.busRows.any(
          (row) => row.id == action.target,
        ),
        ButtonKind.undo => true,
        ButtonKind.effect ||
        ButtonKind.tap ||
        ButtonKind.scene ||
        ButtonKind.sceneStep ||
        ButtonKind.snapshot ||
        ButtonKind.recorder =>
          controller.buttonTargets?.targets.any(
                (t) => t.kind == action.kind && t.key == action.target,
              ) ??
              false,
      },
    );

/// Whether what a button does is on now. Null has no on and off.
bool? buttonActionOn(MixerController controller, ButtonAction action) =>
    _ButtonNow.of(controller, action).on;

/// Does what a button does, for a key that is not on the screen.
Future<void> runButtonAction(
  BuildContext context,
  MixerController controller,
  ButtonAction action,
) async {
  void say(String message) => showConsoleNotice(
    context,
    ConsoleNotice(message, icon: Icons.block, problem: true),
  );
  final now = _ButtonNow.of(controller, action);
  if (now.reason case final reason?) return say('${now.name}: $reason');
  if (now.review case final review?) {
    if (!await _confirm(context, action, review)) return;
    if (action.kind != ButtonKind.recorder) return;
  }
  final error = await controller.store.asOneChange(
    Object(),
    () async => await (now.review != null ? now.result : now.act)?.call(),
  );
  if (error != null && context.mounted) say(error);
}

/// Asks first, unless the button was set up to go at once.
Future<bool> _confirm(
  BuildContext context,
  ButtonAction action,
  MixerActionReview review,
) async {
  if (action.ask) return reviewMixerAction(context, review);
  review.confirm();
  return true;
}

/// Everything a button can do that is not a strip, by kind. A kind that this
/// mixer does not have is left out.
List<(String, List<ButtonAction>)> buttonChoices(MixerController controller) {
  final store = controller.store;
  final targets = controller.buttonTargets?.targets ?? const <ButtonTarget>[];
  List<ButtonAction> of(ButtonKind kind) => [
    for (final target in targets)
      if (target.kind == kind) ButtonAction(kind, target.key, target.name),
  ];
  return [
    for (final group in <(String, List<ButtonAction>)>[
      (
        'Mute groups',
        [
          for (final g in controller.openMuteGroups)
            ButtonAction(
              ButtonKind.muteGroup,
              '$g',
              controller.muteGroupLabel(g),
            ),
        ],
      ),
      (
        'Pages',
        [
          for (final (:key, :page) in controller.pages)
            ButtonAction(ButtonKind.page, key, page.name),
        ],
      ),
      (
        'Mixes',
        [
          for (final row in store.busRows)
            ButtonAction(ButtonKind.mix, row.id, row.name),
        ],
      ),
      ('Effects on and off', of(ButtonKind.effect)),
      ('Tap tempo', of(ButtonKind.tap)),
      ('Recorder', of(ButtonKind.recorder)),
      ('Snapshots', of(ButtonKind.snapshot)),
      ('Show', of(ButtonKind.sceneStep)),
      ('Scenes', of(ButtonKind.scene)),
      (
        'Undo',
        const [ButtonAction(ButtonKind.undo, 'undo', 'Last change')],
      ),
    ])
      if (group.$2.isNotEmpty) group,
  ];
}

/// The levels that the faders show now, one for each strip.
List<ButtonAction> buttonLevels(MixerController controller) => [
  for (final channel in controller.pageOptions)
    if (!channel.master) ?controller.levelAction(channel),
  ?controller.levelAction(controller.master),
];

/// The same as a list, for what cannot be tapped on the screen.
Future<void> showButtonActions(
  BuildContext anchor,
  MixerController controller,
) async {
  final chosen = await showAnchoredPopover<ButtonAction>(label: 'Choose an action', 
    anchor,
    (_) => _ActionList(buttonChoices(controller)),
  );
  if (chosen != null) controller.edit.choose(chosen);
}

/// First the kinds, then what there is of one.
class _ActionList extends StatefulWidget {
  final List<(String, List<ButtonAction>)> groups;
  const _ActionList(this.groups);

  @override
  State<_ActionList> createState() => _ActionListState();
}

class _ActionListState extends State<_ActionList> {
  (String, List<ButtonAction>)? _open;

  Widget _row(
    String label,
    VoidCallback onTap, {
    IconData? icon,
    Widget? end,
  }) => ConsoleButton(
    label: label,
    variant: ConsoleButtonVariant.quiet,
    alignment: end == null
        ? MainAxisAlignment.start
        : MainAxisAlignment.spaceBetween,
    leading: icon == null ? null : Icon(icon),
    trailing: end,
    onPressed: onTap,
  );

  @override
  Widget build(BuildContext context) {
    final open = _open;
    return ListView.builder(
      key: ValueKey(open?.$1),
      shrinkWrap: true,
      primary: false,
      padding: AppDesign.panelPadding,
      itemCount: open == null ? widget.groups.length : open.$2.length + 1,
      itemBuilder: (context, index) {
        if (open == null) {
          final group = widget.groups[index];
          return _row(
            group.$1,
            () => setState(() => _open = group),
            end: const Icon(Icons.chevron_right),
          );
        }
        if (index == 0) {
          return _row(
            open.$1,
            () => setState(() => _open = null),
            icon: Icons.arrow_back,
          );
        }
        final action = open.$2[index - 1];
        return _row(action.name, () => Navigator.pop(context, action));
      },
    );
  }
}

/// On a strip while a button is being placed: tap the strip it goes on, or the
/// key it should press.
class StripPointOverlay extends StatelessWidget {
  final MixerController controller;
  final MixerChannel channel;

  /// Mute, Solo and the fader, where the strip shows them.
  final Map<ButtonKind, Rect> keys;
  const StripPointOverlay({
    super.key,
    required this.controller,
    required this.channel,
    required this.keys,
  });

  String get _target =>
      channel.master ? controller.store.masterProcessingTarget : channel.key;

  /// A level is the one that the fader has now.
  ButtonAction? _action(ButtonKind kind) => kind == ButtonKind.level
      ? controller.gainOnFaders && !channel.master
            ? null
            : controller.levelAction(channel)
      : ButtonAction(kind, _target, channel.name);

  void _choose(ButtonKind kind) {
    if (_action(kind) case final action?) controller.edit.choose(action);
  }

  bool _chosen(ButtonKind kind) {
    final own = _action(kind);
    return own != null && controller.edit.pointed.any(own.sameControl);
  }

  Future<void> _menu(BuildContext anchor) async {
    final kind = await showAnchoredMenu<ButtonKind>(anchor, [
      for (final kind in [
        if (!channel.master || controller.store.showMasterMute) ButtonKind.mute,
        if (!channel.master || controller.store.showMasterSolo) ButtonKind.solo,
        if (_action(ButtonKind.level) != null) ButtonKind.level,
      ])
        PopupMenuItem(
          value: kind,
          child: Text(
            kind == ButtonKind.level
                ? buttonActionLabel(_action(kind)!)
                : '${kind.label} ${channel.name}',
          ),
        ),
    ]);
    if (kind != null) _choose(kind);
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    Widget target(
      String label,
      VoidCallback onTap, {
      Widget? child,
      bool selected = false,
    }) =>
        Semantics(
          button: true,
          selected: selected,
          label: label,
          excludeSemantics: true,
          onTap: onTap,
          child: MouseRegion(
            cursor: SystemMouseCursors.click,
            child: ConsoleFocus(onTap: onTap, child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: onTap,
              child: child ?? const SizedBox.expand(),
            ),),
          ),
        );
    DecoratedBox frame({Widget? child, bool chosen = false}) => DecoratedBox(
      decoration: BoxDecoration(
        color: chosen ? p.accent.withValues(alpha: .25) : null,
        borderRadius: AppDesign.radius,
        border: Border.all(color: p.accent, width: 2),
      ),
      child: child ?? const SizedBox.expand(),
    );
    if (controller.edit.pointsAtStrip) {
      if (channel.master) {
        return ColoredBox(color: p.background.withValues(alpha: .5));
      }
      return target(
        'Button on ${channel.name}',
        () => controller.edit.point((sidebar: false, strip: channel.key)),
        child: Padding(
          padding: const EdgeInsets.all(AppDesign.spaceXs),
          child: frame(
            child: Center(
              child: Icon(Icons.add, size: AppDesign.space2xl, color: p.accent),
            ),
          ),
        ),
      );
    }
    return Stack(
      children: [
        Positioned.fill(
          child: Builder(
            builder: (anchor) =>
                target('Choose on ${channel.name}', () => _menu(anchor)),
          ),
        ),
        for (final MapEntry(key: kind, value: rect) in keys.entries)
          if (kind != ButtonKind.level || _action(kind) != null)
            Positioned.fromRect(
              rect: rect,
              child: target(
                '${kind.label} ${channel.name}',
                () => _choose(kind),
                selected: _chosen(kind),
                child: Padding(
                  padding: const EdgeInsets.all(AppDesign.spaceXs / 2),
                  child: frame(
                    chosen: _chosen(kind),
                    child: _chosen(kind)
                        ? Align(
                            alignment: Alignment.centerRight,
                            child: Icon(
                              Icons.check,
                              size: AppDesign.removeIconSize,
                              color: p.accent,
                            ),
                          )
                        : null,
                  ),
                ),
              ),
            ),
      ],
    );
  }
}
