import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';
import '../mixer/components/toolbar.dart';

typedef MonitorChoice = ({String id, String name, Object authority});

/// Read-only role and mix identity. The normal mixer owns all send edits.
abstract interface class PersonalMixStore {
  List<MonitorChoice> get choices;
  String? get unavailableReason;
  bool get valid;
  String get name;
  String get error;
}

class MixerEntry extends StatelessWidget {
  const MixerEntry({
    super.key,
    required this.store,
    required this.onSettings,
    required this.onEngineer,
    required this.onMonitor,
    required this.onBack,
  });

  final PersonalMixStore store;
  final VoidCallback onSettings;
  final VoidCallback onEngineer;
  final bool Function(MonitorChoice) onMonitor;
  final VoidCallback onBack;

  Future<void> _pick(BuildContext anchor) async {
    final selected = await showAnchoredMenu<MonitorChoice>(anchor, [
      const PopupMenuItem(
        enabled: false,
        child: ConsoleText(
          'Choose your monitor mix',
          tone: ConsoleTextTone.muted,
        ),
      ),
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

    return Column(
      children: [
        Align(
          alignment: Alignment.centerRight,
          child: Padding(
            padding: const EdgeInsets.all(AppDesign.spaceSm),
            child: MixerSettingsButton(onPressed: onSettings),
          ),
        ),
        Expanded(
          child: Center(
            child: SingleChildScrollView(
              padding: AppDesign.pagePadding,
              child: ConstrainedBox(
                constraints: const BoxConstraints(
                  maxWidth: AppDesign.dialogMaxWidth,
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
                    ConsoleNavigationTile(
                      label: 'Front of house',
                      detail: 'Mix the room and monitors',
                      leading: symbol(Icons.tune, palette.accent),
                      outlined: true,
                      onTap: onEngineer,
                    ),
                    const SizedBox(height: AppDesign.spaceMd),
                    Builder(
                      builder: (anchor) => Semantics(
                        hint: reason ?? 'Choose your monitor mix',
                        child: ConsoleNavigationTile(
                          label: 'Musician',
                          detail: reason ?? 'Choose your monitor mix',
                          leading: symbol(
                            Icons.headphones,
                            reason == null ? palette.bus : palette.mutedText,
                          ),
                          trailing: const Icon(Icons.arrow_drop_down),
                          outlined: true,
                          onTap: reason == null ? () => _pick(anchor) : null,
                        ),
                      ),
                    ),
                    const SizedBox(height: AppDesign.spaceSm),
                    ConsoleButton(
                      label: 'Back',
                      variant: ConsoleButtonVariant.quiet,
                      size: ConsoleButtonSize.regular,
                      onPressed: onBack,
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

class PersonalMixPage extends StatelessWidget {
  const PersonalMixPage({
    super.key,
    required this.store,
    required this.onSettings,
    required this.onLeave,
    required this.readout,
    required this.child,
  });

  final PersonalMixStore store;
  final VoidCallback onSettings;
  final VoidCallback onLeave;
  final Widget readout;
  final Widget child;

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: false,
    onPopInvokedWithResult: (didPop, result) {
      if (!didPop) onLeave();
    },
    child: _body(context),
  );

  Widget _body(BuildContext context) {
    if (!store.valid) {
      return ConsoleStatus(
        label: 'This mix is no longer available. Choose your mix again.',
        icon: Icons.headset_off,
        action: ConsoleButton(label: 'Choose mix', onPressed: onLeave),
      );
    }
    return Column(
      children: [
        MixerBarFrame(
          compact:
              MediaQuery.sizeOf(context).width <
              AppDesign.compactToolbarBreakpoint,
          onHome: onLeave,
          homeLabel: 'Leave mix',
          readout: readout,
          actions: [MixerSettingsButton(onPressed: onSettings)],
        ),
        if (store.error.isNotEmpty)
          ConsoleText(
            store.error,
            tone: ConsoleTextTone.danger,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
        Expanded(child: child),
      ],
    );
  }
}
