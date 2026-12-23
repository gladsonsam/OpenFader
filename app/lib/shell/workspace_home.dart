import 'package:material_ui/material_ui.dart';

import '../mixer/controller.dart';
import '../ui/console.dart';
import '../mixer/surface_layout.dart' show BarItem;

/// Workspace tools have a stable home instead of competing with mixer controls.
class WorkspaceHome extends StatelessWidget {
  final VoidCallback onMixer;

  /// Null when the mixer has no controls of its own to browse.
  final VoidCallback? onConsoleControls;
  final ValueChanged<BuildContext> onPages;
  final VoidCallback? onSnapshotSteps;

  /// Null on a device that cannot use a control surface.
  final VoidCallback? onMidi;

  /// What the mixer has. A tile stays while the mixer is away.
  final bool snapshotSteps, consoleControls, setups;

  /// Keys without a tile, for what the mixer does not have.
  final Set<BarItem> absent;

  /// The tile of a key that can also be in the toolbar or the sidebar.
  final Widget Function(BarItem item) item;
  final VoidCallback? onQuit;
  final VoidCallback? onLeaveServer;
  final String leaveServerLabel;
  final String serverError;
  final VoidCallback? onReloadServer;
  final ValueChanged<MixerDestination> onNavigate;
  final ValueChanged<BuildContext> onLayout;
  const WorkspaceHome(
      {super.key,
      required this.onMixer,
      this.onConsoleControls,
      required this.onPages,
      this.onSnapshotSteps,
      this.onMidi,
      this.snapshotSteps = false,
      this.consoleControls = false,
      this.setups = false,
      this.absent = const {},
      required this.item,
      this.onQuit,
      this.onLeaveServer,
      this.leaveServerLabel = 'Disconnect server',
      this.serverError = '',
      this.onReloadServer,
      required this.onNavigate,
      required this.onLayout});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    ConsoleTile tile(String title, IconData icon, VoidCallback? onTap) =>
        ConsoleTile(
            label: title,
            icon: Icon(icon),
            onTap: onTap,
            reason: onTap == null ? 'Not possible now.' : null);
    return SingleChildScrollView(
        padding: const EdgeInsets.all(AppDesign.spaceMd),
        child: Center(
            child: ConstrainedBox(
                constraints:
                    const BoxConstraints(maxWidth: 1100),
                child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      LayoutBuilder(
                        builder: (context, box) => ConsoleSections(children: [
                          ConsoleSectionGrid(
                          columns: ConsoleSectionGrid.columnsFor(
                              box.maxWidth, ConsoleTile.widest),
                          height: ConsoleTile.heightOf(context),
                          children: [
                            tile('Mixer', Icons.tune, onMixer),
                            for (final key in const [
                              BarItem.effects,
                              BarItem.settings,
                              BarItem.meters,
                              BarItem.monitor,
                              BarItem.scenes,
                            ])
                              if (!absent.contains(key)) item(key),
                            if (snapshotSteps)
                              tile('Snapshot steps',
                                  Icons.view_carousel_outlined,
                                  onSnapshotSteps),
                            for (final key in const [
                              BarItem.routing,
                              BarItem.recorder,
                              BarItem.talkback,
                              BarItem.mixTools,
                              BarItem.names,
                              BarItem.channels,
                            ])
                              if (!absent.contains(key)) item(key),
                            Builder(
                                builder: (anchor) => tile(
                                    'Pages',
                                    Icons.layers_outlined,
                                    () => onPages(anchor))),
                            Builder(
                                builder: (anchor) => tile(
                                    'Banks & groups',
                                    Icons.view_column_outlined,
                                    () => onLayout(anchor))),
                            if (consoleControls)
                              tile('Console controls',
                                  Icons.account_tree_outlined,
                                  onConsoleControls),
                            for (final key in const [
                              BarItem.layout,
                              BarItem.solo,
                              BarItem.connections,
                            ])
                              if (!absent.contains(key)) item(key),
                            if (setups) item(BarItem.setups),
                            if (onMidi != null)
                              tile('MIDI', Icons.piano_outlined, onMidi),
                          ]),
                        ])),
                      const SizedBox(height: AppDesign.spaceLg),
                      ConsoleFeedback(message: serverError),
                      if (onReloadServer != null)
                        Align(alignment: Alignment.centerLeft,
                          child: ConsoleButton(label: 'Server sign in',
                            variant: ConsoleButtonVariant.quiet,
                            onPressed: serverError.isEmpty ? null : onReloadServer)),
                      // Begins and ends where the text of a panel does.
                      Padding(
                        padding: EdgeInsets.symmetric(
                            horizontal: AppDesign.spaceMd -
                                ConsoleButtonSize.compact.horizontalPadding),
                        child: Row(children: [
                        Expanded(
                            child: Align(
                                alignment: Alignment.centerLeft,
                                child: ConsoleButton(
                                    label: 'Diagnostics',
                                    variant: ConsoleButtonVariant.quiet,
                                    accent: palette.mutedText,
                                    onPressed: () =>
                                        onNavigate(MixerDestination.debug)))),
                        if (onLeaveServer != null)
                          ConsoleButton(
                              label: leaveServerLabel,
                              variant: ConsoleButtonVariant.quiet,
                              onPressed: onLeaveServer),
                        if (onQuit != null)
                          ConsoleButton(
                              label: 'Quit OpenFader',
                              variant: ConsoleButtonVariant.quiet,
                              onPressed: onQuit),
                      ])),
                    ]))),
      );
  }
}
