// Mixer data/write contract, independent of any screen composition.
import '../core/channel_name.dart';

import 'dart:ui' show Color;

import 'package:flutter/foundation.dart';

import '../engine.dart';
import '../screens/meters.dart' show BridgeGroup, BridgeTap;

typedef MixerActionReview = ({
  String title,
  String detail,
  String action,
  VoidCallback confirm,
});

typedef MixerSoloReview = MixerActionReview;
typedef MixerMuteGroup = ({
  bool? muted,
  String? reason,
  VoidCallback? toggle,
  MixerActionReview? review,
});

typedef MixerGroupNote = ({String detail, String? mutedBy});

/// One bank-rail segment (bankDefs in the web layer).
class MixerBank {
  final String key;
  final String label;
  final Color color;
  final Color text;

  const MixerBank({
    required this.key,
    required this.label,
    required this.color,
    required this.text,
  });
}

enum MixerBusRole { main, aux, other }

/// What a mix is for, as the mixer says. Lists show them in this order.
enum MixKind {
  main('Mains'),
  bus('Buses'),
  matrix('Matrices'),
  effects('Effects'),
  group('Subgroups'),
  other('Other');

  /// Over the mixes of this kind.
  final String label;
  const MixKind(this.label);

  /// Of the family of a strip.
  static MixKind of(Object? family) => switch (family) {
    'main' => main,
    'bus' => bus,
    'mtx' => matrix,
    'fxsnd' => effects,
    'subgroup' => group,
    _ => other,
  };
}

class MixerBusRow {
  final String id;
  final String name;

  /// What this output was called last time, until the mixer sends its name.
  final String? remembered;
  final String sub;
  final bool muted;
  final bool active;
  final MixerBusRole role;
  final MixKind kind;

  final bool insert;
  final ValueNotifier<double> meter; // 0..1 fill fraction

  const MixerBusRow({
    required this.id,
    required this.name,
    this.remembered,
    required this.sub,
    required this.muted,
    required this.active,
    this.insert = false,
    required this.meter,
    this.role = MixerBusRole.other,
    this.kind = MixKind.other,
  });
}

/// How a fade ends that its own button stopped, or that somebody took over by
/// moving the fader.
const levelFadeStopped = 'The fade was stopped',
    levelFadeMoved = 'The fader was moved';

/// Minimal store contract the mixer screen renders. Implemented by the
/// shell/owner over the live engine or a fixture sim. Meters arrive via
/// stable [ValueNotifier]s updated in place by [pollMeters] so the 80 ms
/// loop never rebuilds widgets; per-strip control state (fader/mute/pan)
/// rides the same pattern so one strip rebuilds from its own notifier while
/// the shell and siblings stay quiet. Structural state (strips/bank/bus,
/// solo banner) notifies through [ChangeNotifier].
abstract class MixerStore extends ChangeNotifier implements ChannelNameStore {
  List<Strip> get strips;

  /// Stable identity of the current mixer connection. Saved selections are
  /// scoped to this key so two mixers, a remote host and the offline sim never
  /// inherit each other's layer or view.
  String get mixerScope;
  /// Selected level destination, including distinct linked output members.
  String get mixerFaderDestination;

  /// Called just before [mixerFaderDestination] changes, while a write still
  /// goes to the old mix.
  Set<void Function()> get beforeMixChange;

  /// Says something about a control, over the toolbar.
  void showControlNotice(String message);

  /// The strips on screen, so a mixer that is polled is asked for them first.
  void showStrips(List<int> channels) {}

  /// Descriptor-based membership of the current mixer surface. Independent
  /// of hydration, permissions, locks and whether a fader is currently ready.
  bool isMixerStripVisible(Strip strip);

  /// Complete roster for group editing, independent of the current bank.
  List<Strip> get assignmentStrips;
  double panOf(int ch);
  bool soloOf(int ch);
  bool get hasSolo;
  ValueNotifier<double> meterOf(int ch);

  /// The meters of every channel, as on the Meters page.
  List<BridgeGroup> get groups;
  BridgeTap tapOf(int ch);
  ValueNotifier<double> get masterMeter;
  double get masterFader;
  bool get masterMuted;
  bool get showMasterSolo;
  bool get showMasterMute;
  String get masterName;

  /// The name of a strip and of the chosen output from the last connection,
  /// until the mixer sends its own. Show them dimmed.
  String? rememberedName(Strip strip);
  String? get rememberedMasterName;
  List<MixerBank> get banks;
  String get bank;

  /// Every channel of a bank, including ones hidden for now.
  List<String> bankKeys(String bank);
  String get emptyBankMessage;
  bool get bankLoading => strips.isEmpty;
  List<MixerBusRow> get busRows;
  bool get sendsOnFaders;

  /// The channel of the output with the ID of a [MixerBusRow], which has its
  /// color.
  int? mixChannel(String id);

  /// Stable per-strip control notifiers, updated in place on the hot path
  /// (fader/mute/pan drags and taps) without a global notify. Strips listen
  /// to their own ch only.
  ValueListenable<MixerGroupNote> controlGroupNoteOf(int ch);
  ValueNotifier<double> faderOf(int ch);

  /// Surface send fader when a mix is selected; separate from channel LR.
  ValueNotifier<double> mixerFaderOf(int ch);
  void setMixerFader(int ch, double value);
  ValueNotifier<bool> muteOf(int ch);

  /// Whether [muteOf] is what the mixer reported, not what was asked of it.
  bool muteConfirmed(int ch);

  /// The mute of the channel itself, also while the faders show a mix.
  ValueNotifier<bool> channelMuteOf(int ch);

  /// Fires when the frequency, gain or Q of an EQ band on the strip moves.
  ValueListenable<int> eqChangesOf(int ch);
  ValueNotifier<double> panNoteOf(int ch);
  ValueNotifier<bool> soloNoteOf(int ch);
  ValueNotifier<double> get masterFaderNote;
  ValueNotifier<bool> get masterMutedNote;

  /// 80 ms meter-loop target: pull engine
  /// levels into the meter notifiers in place; no setState here.
  Future<void> pollMeters();

  void setFader(int ch, double v); // cmdFader
  void setMute(int ch, bool muted); // Mute
  void toggleSolo(int ch); // Solo
  MixerSoloReview? soloReview(int? ch);
  MixerMuteGroup muteGroup(int index);
  bool get canClearSolos;
  void clearSolos(); // ClearSolo
  void setPan(int ch, double v); // Surface pan for the selected mix.
  void setMasterFader(double v); // MainFader
  void setMasterMuted(bool muted);
  void selectBus(String id); // bus master pick
  void setBank(String key);
}
