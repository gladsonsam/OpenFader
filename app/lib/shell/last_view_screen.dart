/// The last known mixer under a note that says what the app is doing.
library;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../core/timings.dart';
import '../mixer/components/bar_keys.dart';
import '../mixer/components/layout_panel.dart' show MonitorChannelsButton;
import '../mixer/components/toolbar.dart';
import '../mixer/page.dart';
import '../screens/personal_mix.dart';
import '../ui/console.dart';
import 'last_view.dart';
import 'shell.dart';

/// What the app is doing, or what went wrong.
class LastViewNote {
  final String step;
  final String count;
  final double? progress;
  final String message;
  final bool failed;
  final List<Widget> actions;

  const LastViewNote({
    required this.step,
    this.count = '',
    this.progress,
    this.message = '',
    this.failed = false,
    this.actions = const [],
  });

  /// What the note says while everything goes fast.
  const LastViewNote.connecting(String name)
    : this(step: 'Connecting to $name', progress: 0);

  LastViewNote at(String step, double? progress) =>
      LastViewNote(step: step, progress: progress);

  /// The note stays as it is for this long. On a slow device each change of
  /// it takes time from the connection.
  static const calm = Duration(milliseconds: 1500);

  bool sameAs(LastViewNote other) =>
      step == other.step &&
      count == other.count &&
      progress == other.progress &&
      message == other.message &&
      failed == other.failed &&
      actions.length == other.actions.length;
}

class LastViewScreen extends StatelessWidget {
  final LastView view;

  /// Only the note is built again when it changes.
  final ValueListenable<LastViewNote?> note;

  const LastViewScreen({super.key, required this.view, required this.note});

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
                  // A scrollbar that is not shown still draws the page again.
                  child: ScrollConfiguration(
                    behavior: ScrollConfiguration.of(
                      context,
                    ).copyWith(scrollbars: false),
                    child: _LastMixer(view),
                  ),
                ),
              ),
            ),
          ),
        ),
        ValueListenableBuilder(
          valueListenable: note,
          builder: (context, note, _) =>
              note == null ? const SizedBox.shrink() : _NoteLayer(note),
        ),
      ],
    );
  }
}

class _NoteLayer extends StatelessWidget {
  final LastViewNote note;
  const _NoteLayer(this.note);

  String get _step => note.count.isEmpty
      ? note.step
      : '${note.step}, ${note.count}';

  @override
  Widget build(BuildContext context) => Stack(
    fit: StackFit.expand,
    children: [
      SafeArea(
        child: Align(
          alignment: Alignment.topCenter,
          child: note.failed
              ? null
              : ConsoleProgressBar(value: note.progress, label: _step),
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
              child: _panel(context),
            ),
          ),
        ),
      ),
    ],
  );

  Widget _panel(BuildContext context) {
    final LastViewNote(:message, :failed, :actions) = note;
    final text = Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ConsoleText(
          _step,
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
          tools: [
            if (!mixer.store.accessLocked) MonitorChannelsButton(mixer),
          ],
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
