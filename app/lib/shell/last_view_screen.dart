/// The last known mixer under a note that says what the app is doing.
library;

import 'package:material_ui/material_ui.dart';

import '../core/timings.dart';
import '../mixer/components/bar_keys.dart';
import '../mixer/components/toolbar.dart';
import '../mixer/page.dart';
import '../screens/personal_mix.dart';
import '../ui/console.dart';
import 'last_view.dart';
import 'shell.dart';

class LastViewScreen extends StatelessWidget {
  final LastView view;

  /// What is being done, or what went wrong.
  final String step;
  final String count;
  final double? progress;
  final String message;
  final bool failed;
  final List<Widget> actions;

  const LastViewScreen({
    super.key,
    required this.view,
    required this.step,
    this.count = '',
    this.progress,
    this.message = '',
    this.failed = false,
    this.actions = const [],
  });

  @override
  Widget build(BuildContext context) {
    Timings.markFrame('last-view-shown');
    return Stack(
      fit: StackFit.expand,
      children: [
        // Drawn once: nothing in it moves until the mixer takes its place.
        RepaintBoundary(
          child: Semantics(
            label: 'Last known view of the mixer. Its controls are locked.',
            excludeSemantics: true,
            child: ExcludeFocus(
              child: AbsorbPointer(
                // A cover is cheaper on slow devices than a transparent page.
                child: DecoratedBox(
                  position: DecorationPosition.foreground,
                  decoration: BoxDecoration(
                    color: ConsolePalette.of(context).background.withValues(
                      alpha: 1 - AppDesign.lastKnownOpacity,
                    ),
                  ),
                  child: _LastMixer(view),
                ),
              ),
            ),
          ),
        ),
        SafeArea(
          child: Align(
            alignment: Alignment.topCenter,
            child: failed
                ? null
                : ConsoleProgressBar(
                    value: progress,
                    label: count.isEmpty ? step : '$step, $count',
                  ),
          ),
        ),
        SafeArea(
          child: Align(
            // Over the previews, clear of the names and the faders.
            alignment: Alignment.topCenter,
            child: Padding(
              padding: const EdgeInsets.all(AppDesign.spaceMd).copyWith(
                top:
                    AppDesign.spaceMd +
                    (AppDesign.landscapePhone(MediaQuery.sizeOf(context))
                        ? 0
                        : AppDesign.toolbarHeight),
              ),
              child: ConstrainedBox(
                constraints: const BoxConstraints(
                  maxWidth: AppDesign.dialogMaxWidth,
                ),
                child: _note(context),
              ),
            ),
          ),
        ),
      ],
    );
  }

  Widget _note(BuildContext context) {
    final text = Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ConsoleText(
          count.isEmpty ? step : '$step, $count',
          role: ConsoleTextRole.controlLabel,
          tone: failed ? ConsoleTextTone.danger : ConsoleTextTone.normal,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
        ConsoleText(
          message.isEmpty
              ? 'Last known view. Controls unlock when the mixer answers.'
              : message,
          role: ConsoleTextRole.body,
          tone: ConsoleTextTone.muted,
          maxLines: 3,
          overflow: TextOverflow.ellipsis,
        ),
      ],
    );
    final stacked =
        actions.length > 1 &&
        MediaQuery.sizeOf(context).width < AppDesign.dialogMaxWidth;
    return ConsolePanel(
      child: Semantics(
        liveRegion: true,
        child: stacked
            ? Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: AppDesign.spaceSm,
                children: [
                  text,
                  Row(
                    mainAxisAlignment: MainAxisAlignment.end,
                    spacing: AppDesign.spaceSm,
                    children: actions,
                  ),
                ],
              )
            : Row(
                spacing: AppDesign.spaceMd,
                children: [Expanded(child: text), ...actions],
              ),
      ),
    );
  }
}

/// The mixer page of the shell, drawn from the saved stores.
class _LastMixer extends StatelessWidget {
  final LastView view;
  const _LastMixer(this.view);

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    final mixer = view.mixer;
    if (view.personal.active) {
      return U4Shell(
        header: const SizedBox.shrink(),
        bottomSafeArea: false,
        child: PersonalMixPage(
          store: view.personal,
          onSettings: () {},
          onLeave: () {},
          readout: ConsoleText(
            'My mix · ${view.personal.name}',
            role: ConsoleTextRole.sectionTitle,
            tone: ConsoleTextTone.accent,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          child: MixerPage(
            controller: mixer,
            embedded: true,
            personalMix: true,
            personalMixValid: () => view.personal.valid,
            onNavigate: (_) {},
          ),
        ),
      );
    }
    final side = AppDesign.landscapePhone(size);
    final actions = BarActions(
      onNavigate: (_) {},
      onHome: () {},
      onOpenTools: () {},
      onRecorder: () {},
      onEditLayout: () {},
    );
    Widget toolbar() => MixerToolbar(
      controller: mixer,
      side: side,
      compact: size.width < AppDesign.compactToolbarBreakpoint,
      actions: actions,
      onHome: () {},
      homeLabel: 'Back to Connections',
    );
    return U4Shell(
      header: side ? const SizedBox.shrink() : toolbar(),
      bottomSafeArea: false,
      child: MixerPage(
        controller: mixer,
        embedded: true,
        sideToolbar: side ? toolbar() : null,
        onHome: () {},
        onNavigate: (_) {},
        bar: actions,
      ),
    );
  }
}
