import 'package:material_ui/material_ui.dart';

import '../mixer/controller.dart';
import '../ui/console.dart';
import '../widgets/channel_symbol.dart';

/// Workspace tools have a stable home instead of competing with mixer controls.
class WorkspaceHome extends StatelessWidget {
  final VoidCallback onMixer;
  final VoidCallback onConnections;

  /// Null when the mixer has no controls of its own to browse.
  final VoidCallback? onConsoleControls;
  final ValueChanged<BuildContext> onPages;
  final VoidCallback? onRecorder;
  final VoidCallback? onSnapshotSteps, onEditLayout;

  /// Clears the solos. Here for when neither bar has it.
  final Widget? clearSolos;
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
      required this.onConnections,
      this.onConsoleControls,
      required this.onPages,
      this.onRecorder,
      this.onSnapshotSteps,
      this.onEditLayout,
      this.clearSolos,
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
    VoidCallback go(MixerDestination to) => () => onNavigate(to);
    ConsoleTile tile(String title, IconData icon, VoidCallback onTap) =>
        ConsoleTile(label: title, icon: Icon(icon), onTap: onTap);
    return SingleChildScrollView(
        padding: const EdgeInsets.all(AppDesign.spaceMd),
        child: Center(
            child: ConstrainedBox(
                constraints:
                    const BoxConstraints(maxWidth: 1100),
                child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      GridView.extent(
                          maxCrossAxisExtent: ConsoleTile.widest,
                          mainAxisSpacing: AppDesign.spaceSm,
                          crossAxisSpacing: AppDesign.spaceSm,
                          mainAxisExtent: ConsoleTile.heightOf(context),
                          shrinkWrap: true,
                          physics: const NeverScrollableScrollPhysics(),
                          children: [
                            tile('Mixer', Icons.tune, onMixer),
                            ConsoleTile(
                                label: 'Effects',
                                icon: const EffectsIcon(),
                                onTap: go(MixerDestination.fx)),
                            tile('Meters', Icons.bar_chart,
                                go(MixerDestination.meters)),
                            tile('Scenes', Icons.bookmarks_outlined,
                                go(MixerDestination.scenes)),
                            if (onSnapshotSteps != null)
                              tile('Snapshot steps',
                                  Icons.view_carousel_outlined,
                                  onSnapshotSteps!),
                            tile('Routing', Icons.alt_route,
                                go(MixerDestination.routing)),
                            if (onRecorder != null)
                              tile('Recorder', Icons.fiber_manual_record,
                                  onRecorder!),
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
                            if (onConsoleControls case final open?)
                              tile('Console controls',
                                  Icons.account_tree_outlined, open),
                            if (onEditLayout case final edit?)
                              tile('Edit layout',
                                  Icons.dashboard_customize_outlined, edit),
                            ?clearSolos,
                            tile('Connections', Icons.router_outlined,
                                onConnections),
                            tile('Settings', Icons.settings_outlined,
                                go(MixerDestination.settings)),
                          ]),
                      const SizedBox(height: AppDesign.spaceLg),
                      ConsoleFeedback(message: serverError),
                      if (onReloadServer != null)
                        Align(alignment: Alignment.centerLeft,
                          child: ConsoleButton(label: 'Server sign in',
                            variant: ConsoleButtonVariant.quiet,
                            onPressed: serverError.isEmpty ? null : onReloadServer)),
                      Row(children: [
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
                      ]),
                    ]))),
      );
  }
}
