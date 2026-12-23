/// The mixer as it was left, until the real one can take its place.
library;

import 'package:material_ui/material_ui.dart';

import '../core/timings.dart';
import '../mixer/components/bar_keys.dart';
import '../mixer/components/bar_status.dart';
import '../mixer/components/layout_panel.dart' show MonitorChannelsButton;
import '../mixer/components/not_live.dart';
import '../mixer/components/toolbar.dart';
import '../mixer/page.dart';
import '../ui/console.dart';
import 'last_view.dart';
import 'shell.dart';

class LastViewScreen extends StatelessWidget {
  final LastView view;

  /// Only the bar is built again when it changes.
  final BarStatusSource status;

  const LastViewScreen({super.key, required this.view, required this.status});

  @override
  Widget build(BuildContext context) {
    Timings.markFrame('last-view-shown');
    return NotLive(
      status: status,
      // A scrollbar that is not shown still draws the page again.
      child: ScrollConfiguration(
        behavior: ScrollConfiguration.of(context).copyWith(scrollbars: false),
        child: _LastMixer(view, status),
      ),
    );
  }
}

/// The mixer page of the shell, drawn from the saved stores.
class _LastMixer extends StatelessWidget {
  final LastView view;
  final BarStatusSource status;
  const _LastMixer(this.view, this.status);

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    final compact = size.width < AppDesign.compactToolbarBreakpoint;
    final mixer = view.mixer;
    final side = AppDesign.landscapePhone(size);
    if (view.personal.active) {
      final keys = [
        if (!mixer.store.accessLocked) MonitorChannelsButton(mixer),
        MixerSettingsButton(onPressed: () {}),
      ];
      final page = RepaintBoundary(
        child: MixerPage(
          controller: mixer,
          embedded: true,
          personalMix: true,
          personalMixValid: () => view.personal.valid,
          onNavigate: (_) {},
        ),
      );
      return U4Shell(
        header: side
            ? const SizedBox.shrink()
            : MixerStatusBar(
                source: status,
                compact: compact,
                over: 'My mix · ${view.personal.name}',
                keys: keys,
              ),
        bottomSafeArea: false,
        child: side
            ? MixerSideBar(
                left: mixer.surface.railLeft,
                bar: (_) => Align(
                  alignment: Alignment.topCenter,
                  child: MixerSideStatus(
                    source: status,
                    bar: (status) => MixerSideFrame(
                      onHome: status.onLeave,
                      homeLabel: 'Connections',
                      keys: [
                        for (final key in keys) NotLive.still(context, key),
                      ],
                      readout: MixerSideConnecting(status.name),
                    ),
                  ),
                ),
                child: page,
              )
            : page,
      );
    }
    final actions = BarActions(
      onNavigate: (_) {},
      onHome: () {},
      onOpenTools: () {},
      onRecorder: () {},
      onEditLayout: () {},
      // The same keys as on the live page, so that none of them moves.
      absent: view.absent,
    );
    Widget toolbar() => MixerToolbar(
      controller: mixer,
      side: side,
      compact: compact,
      actions: actions,
      status: status,
    );
    return U4Shell(
      header: side ? const SizedBox.shrink() : toolbar(),
      bottomSafeArea: false,
      // Drawn once: nothing in it moves until the mixer takes its place.
      child: RepaintBoundary(
        child: MixerPage(
          controller: mixer,
          embedded: true,
          sideToolbar: side ? toolbar() : null,
          onHome: () {},
          onNavigate: (_) {},
          bar: actions,
        ),
      ),
    );
  }
}
