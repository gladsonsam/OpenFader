import 'package:material_ui/material_ui.dart';

import '../boot/launch_screen.dart' show LaunchMark;
import '../ui/console.dart';
import '../mixer/components/toolbar.dart';
import '../mixer/components/bar_keys.dart';

typedef MonitorChoice = ({String id, String name, Object authority});

/// Read-only role and mix identity. The normal mixer owns all send edits.
abstract interface class PersonalMixStore {
  List<MonitorChoice> get choices;
  String? get unavailableReason;

  /// Everything is read, and there is no mix to choose.
  bool get none;
  bool get valid;

  /// After a reconnect, until the mixer has shown whether it has the mix.
  bool get waiting;

  /// A mix is stereo now, and the host opened one side of it.
  bool get halfMix;
  String get name;

  /// A show for a mixer that is not here.
  bool get prepared;
}

class MixerEntry extends StatelessWidget {
  const MixerEntry({
    super.key,
    required this.store,
    required this.onSettings,
    required this.onEngineer,
    required this.onMonitors,
    required this.onBroadcast,
    required this.onSkip,
    required this.freshLayout,
    required this.onMonitor,
    required this.onBack,
  });

  final PersonalMixStore store;
  final VoidCallback onSettings;
  final VoidCallback onEngineer, onMonitors, onBroadcast;

  /// To the mixer as it is, to choose another time.
  final VoidCallback onSkip;

  /// The first run: the layout is not edited yet and follows the choice.
  /// Otherwise there is only the way in to choose.
  final bool freshLayout;
  final bool Function(MonitorChoice) onMonitor;
  final VoidCallback onBack;

  Future<void> _pick(BuildContext anchor) async {
    final selected = await showAnchoredMenu<MonitorChoice>(anchor, [
      for (final choice in store.choices)
        PopupMenuItem(
          value: choice,
          height: AppDesign.controlHeight,
          child: ConsoleText(
            choice.name,
            role: ConsoleTextRole.controlLabel,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
    ]);
    if (anchor.mounted && selected != null && !onMonitor(selected)) {
      showConsoleFeedback(anchor, 'The mixer changed. Choose your mix again.');
    }
  }

  @override
  Widget build(BuildContext context) {
    final reason = store.unavailableReason;
    final palette = ConsolePalette.of(context);
    final large = ConsoleDensity.of(context).largeTargets;
    Widget symbol(IconData icon, Color color) => DecoratedBox(
      decoration: BoxDecoration(
        color: palette.chip,
        borderRadius: AppDesign.radius,
      ),
      child: Padding(
        padding: large
            ? AppDesign.panelPadding
            : const EdgeInsets.all(AppDesign.spaceSm),
        child: Icon(icon, size: AppDesign.space2xl, color: color),
      ),
    );

    // All choices in view on a phone on its side.
    final size = MediaQuery.sizeOf(context);
    final sideways = AppDesign.landscapePhone(size);
    final roles = [
      ConsoleNavigationTile(
        label: 'Front of house',
        detail: freshLayout ? 'Mix the room' : 'Mix the room and monitors',
        leading: symbol(Icons.tune, palette.accent),
        outlined: true,
        onTap: onEngineer,
      ),
      if (freshLayout)
        ConsoleNavigationTile(
          label: 'Monitors',
          detail: 'Mix what the band hears',
          leading: symbol(Icons.speaker, palette.amber),
          outlined: true,
          onTap: onMonitors,
        ),
      if (freshLayout)
        ConsoleNavigationTile(
          label: 'Broadcast',
          detail: 'Mix a stream or recording',
          leading: symbol(Icons.videocam_outlined, palette.meter),
          outlined: true,
          onTap: onBroadcast,
        ),
      if (!store.none)
        Builder(
          builder: (anchor) => ConsoleNavigationTile(
            label: 'Musician',
            detail: reason ?? 'Change only your own mix',
            leading: symbol(
              Icons.headphones,
              reason == null ? palette.bus : palette.mutedText,
            ),
            trailing: const ConsoleSelectArrow(),
            outlined: true,
            onTap: reason == null ? () => _pick(anchor) : null,
          ),
        ),
    ];

    // In two rows where the words would have no room beside each other.
    final across = size.width >= roles.length * AppDesign.touchTarget * 4.5
        ? roles.length
        : (roles.length / 2).ceil();

    return Column(
      children: [
        _SettingsCorner(onSettings),
        Expanded(
          child: Center(
            child: SingleChildScrollView(
              padding: AppDesign.pagePadding,
              child: ConstrainedBox(
                constraints: BoxConstraints(
                  maxWidth: sideways
                      ? double.infinity
                      : AppDesign.dialogMaxWidth,
                ),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    const ConsoleText(
                      'How are you mixing?',
                      role: ConsoleTextRole.pageTitle,
                      textAlign: TextAlign.center,
                    ),
                    const SizedBox(height: AppDesign.spaceXl),
                    if (sideways)
                      Column(
                        spacing: AppDesign.spaceMd,
                        children: [
                          for (var at = 0; at < roles.length; at += across)
                            IntrinsicHeight(
                              child: Row(
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                spacing: AppDesign.spaceMd,
                                children: [
                                  for (final role in roles.skip(at).take(across))
                                    Expanded(child: role),
                                ],
                              ),
                            ),
                        ],
                      )
                    else
                      Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        spacing: AppDesign.spaceMd,
                        children: roles,
                      ),
                    const SizedBox(height: AppDesign.spaceMd),
                    Row(
                      spacing: AppDesign.spaceMd,
                      children: [
                        for (final (label, action) in [
                          ('Back', onBack),
                          if (freshLayout) ('Skip', onSkip),
                        ])
                          Expanded(
                            child: ConsoleKey(
                              label: label,
                              expand: true,
                              onPressed: action,
                            ),
                          ),
                      ],
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
        const SizedBox(height: AppDesign.controlBarMinHeight),
      ],
    );
  }
}

const _halfMix = 'One side of your stereo mix is missing';
const _halfMixHelp = 'Ask the engineer to add the other side.';

/// For a device that the host gave mixes: which of them.
class AssignedMixEntry extends StatelessWidget {
  const AssignedMixEntry({
    super.key,
    required this.store,
    required this.ready,
    required this.onSettings,
    required this.onMonitor,
    required this.onBack,
  });

  final PersonalMixStore store;

  /// Whether every mix is known. One alone opens by itself.
  final bool ready;
  final VoidCallback onSettings, onBack;
  final bool Function(MonitorChoice) onMonitor;

  @override
  Widget build(BuildContext context) {
    final choices = store.choices;
    final back = ConsoleKey(label: 'Back', onPressed: onBack);
    if (ready && store.halfMix && choices.isEmpty) {
      return ConsoleStatus(
        label: _halfMix,
        detail: _halfMixHelp,
        icon: Icons.headset_off,
        action: back,
      );
    }
    if (!ready || choices.length == 1 && !store.halfMix) {
      // The start screen goes on until there is a mix to show.
      return Stack(
        children: [
          const LaunchMark(label: 'Opening the mixer'),
          Align(
            alignment: Alignment.bottomCenter,
            child: Padding(
              padding: const EdgeInsets.all(AppDesign.spaceXl),
              child: back,
            ),
          ),
        ],
      );
    }
    // More than a few stand in two columns, where they fit.
    final size = MediaQuery.sizeOf(context);
    final columns =
        choices.length > 3 &&
            (size.width >= AppDesign.twoColumnBreakpoint ||
                AppDesign.landscapePhone(size))
        ? 2
        : 1;
    return Column(
      children: [
        _SettingsCorner(onSettings),
        Expanded(
          child: Center(
            child: SingleChildScrollView(
              padding: AppDesign.pagePadding,
              child: ConstrainedBox(
                constraints: BoxConstraints(
                  maxWidth: AppDesign.dialogMaxWidth * columns,
                ),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: AppDesign.spaceMd,
                  children: [
                    const ConsoleText(
                      'Choose your mix',
                      role: ConsoleTextRole.pageTitle,
                      textAlign: TextAlign.center,
                    ),
                    ConsoleKeys(
                      columns: columns,
                      children: [
                        for (final choice in choices)
                          ConsoleNavigationTile(
                            label: choice.name,
                            leading: Icon(
                              Icons.headphones,
                              color: ConsolePalette.of(context).bus,
                            ),
                            outlined: true,
                            onTap: () {
                              if (!onMonitor(choice)) {
                                showConsoleFeedback(
                                  context,
                                  'The mixer changed. Choose your mix again.',
                                );
                              }
                            },
                          ),
                      ],
                    ),
                    if (store.halfMix)
                      const ConsoleText(
                        '$_halfMix. $_halfMixHelp',
                        tone: ConsoleTextTone.muted,
                        textAlign: TextAlign.center,
                      ),
                    ConsoleKey(label: 'Back', expand: true, onPressed: onBack),
                  ],
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }
}

class PersonalMixPage extends StatelessWidget {
  const PersonalMixPage({
    super.key,
    required this.store,
    required this.onSettings,
    required this.onLeave,
    this.only = false,
    required this.readout,
    this.side = false,
    this.sideLeft = false,
    this.away = false,
    this.cover,
    this.tools = const [],
    required this.child,
  });

  final PersonalMixStore store;
  final VoidCallback onSettings;
  final VoidCallback onLeave;

  /// There is no other mix, so [onLeave] leaves the mixer.
  final bool only;
  final Widget readout;

  /// The bar stands beside the mix, on a phone on its side.
  final bool side, sideLeft;

  /// The mixer is away. [child] shows the mix as it was, or says so.
  final bool away;

  /// Over the readout. The keys of the bar stay free.
  final Widget? cover;

  /// Keys before the one for Settings.
  final List<Widget> tools;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    if (!away && store.waiting) {
      return ConsoleStatus(
        label: 'Reading your mix',
        loading: true,
        action: ConsoleButton(label: 'Choose mix', onPressed: onLeave),
      );
    }
    if (!away && !store.valid && store.halfMix) {
      return ConsoleStatus(
        label: _halfMix,
        detail: _halfMixHelp,
        icon: Icons.headset_off,
        action: ConsoleButton(label: 'Leave mix', onPressed: onLeave),
      );
    }
    if (!away && !store.valid) {
      return ConsoleStatus(
        label: 'This mix is no longer available. Choose your mix again.',
        icon: Icons.headset_off,
        action: ConsoleButton(label: 'Choose mix', onPressed: onLeave),
      );
    }
    const leave = 'Leave mix';
    final out = only ? Icons.logout : Icons.arrow_back;
    final keys = [...tools, MixerSettingsButton(onPressed: onSettings)];
    Widget bar(Widget frame) => ConsoleBarCover(
      cover: cover ?? const SizedBox.shrink(),
      child: ConsoleFocusArea(place: ConsoleAreaPlace.bar, child: frame),
    );
    if (side) {
      return MixerSideBar(
        left: sideLeft,
        bar: (_) => Align(
          alignment: Alignment.topCenter,
          child: bar(
            MixerSideFrame(
              onHome: onLeave,
              homeLabel: leave,
              homeIcon: out,
              keys: keys,
              mark: store.prepared ? const PreparedShowMark(wide: true) : null,
              readout: readout,
            ),
          ),
        ),
        child: child,
      );
    }
    return Column(
      children: [
        bar(
          MixerBarFrame(
            compact:
                MediaQuery.sizeOf(context).width <
                AppDesign.compactToolbarBreakpoint,
            onHome: onLeave,
            homeLabel: leave,
            homeIcon: out,
            homeStays: true,
            mark: store.prepared
                ? PreparedShowMark(
                    compact:
                        MediaQuery.sizeOf(context).width <
                        AppDesign.compactToolbarBreakpoint,
                  )
                : null,
            readout: readout,
            actions: keys,
          ),
        ),
        Expanded(child: child),
      ],
    );
  }
}

/// The way to Settings on a page without a bar.
class _SettingsCorner extends StatelessWidget {
  final VoidCallback onPressed;
  const _SettingsCorner(this.onPressed);

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.centerRight,
    child: Padding(
      padding: const EdgeInsets.all(AppDesign.spaceSm),
      child: MixerSettingsButton(onPressed: onPressed),
    ),
  );
}
