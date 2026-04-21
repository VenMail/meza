import 'package:flutter/material.dart';

import '../design/tokens.dart';

/// One quiz question for the UI. Server ids stay as strings here so we
/// don't couple the widget to the API DTOs.
class QuizQuestionView {
  const QuizQuestionView({
    required this.id,
    required this.prompt,
    this.choices = const <String>[],
    this.correctChoiceIndex,
    this.sensitive = false,
  });

  /// Opaque question id.
  final String id;
  final String prompt;

  /// For multiple-choice: handle strings (resolved client-side from
  /// person ids). For free-text: empty.
  final List<String> choices;

  /// Index into `choices` of the correct answer. `null` → free-text.
  final int? correctChoiceIndex;

  final bool sensitive;

  bool get isMultipleChoice => correctChoiceIndex != null;
}

/// The quiz surface. Presents one question at a time, records the
/// outcome per-question, and exits with the user's answers.
///
/// The UI never reveals whether a given answer was right in the moment —
/// the whole-quiz result is all the user sees, per ADR 0006 §3. A wrong
/// pick doesn't let an attacker A/B their way to the right one.
class QuizScreen extends StatefulWidget {
  const QuizScreen({
    super.key,
    required this.questions,
    required this.passThreshold,
    required this.onComplete,
  });

  final List<QuizQuestionView> questions;

  /// User must get this many right to pass. Server enforces with the
  /// full adaptive ladder; the widget just marches through the list.
  final int passThreshold;

  /// Fires when every question has been answered. The outcome list
  /// maps question id → whether the user's answer was correct.
  final void Function(Map<String, bool> answers, bool passed) onComplete;

  @override
  State<QuizScreen> createState() => _QuizScreenState();
}

class _QuizScreenState extends State<QuizScreen> {
  int _current = 0;
  final Map<String, bool> _outcomes = <String, bool>{};
  int? _selectedChoiceIndex;
  final TextEditingController _freeText = TextEditingController();

  @override
  void dispose() {
    _freeText.dispose();
    super.dispose();
  }

  void _submit() {
    if (_current >= widget.questions.length) return;
    final q = widget.questions[_current];
    final correct = _isCorrect(q);
    setState(() {
      _outcomes[q.id] = correct;
      _selectedChoiceIndex = null;
      _freeText.clear();
      _current += 1;
    });
    if (_current >= widget.questions.length) {
      final passed = _outcomes.values.where((v) => v).length >= widget.passThreshold;
      widget.onComplete(Map<String, bool>.from(_outcomes), passed);
    }
  }

  bool _isCorrect(QuizQuestionView q) {
    if (q.isMultipleChoice) {
      return _selectedChoiceIndex == q.correctChoiceIndex;
    }
    // Free-text: case-insensitive substring match is the floor. The
    // server's fuzzy match is stricter; this lets us acknowledge
    // obviously-right answers without a round-trip.
    final answer = _freeText.text.trim().toLowerCase();
    if (answer.isEmpty) return false;
    return q.prompt.toLowerCase().contains(answer) ||
        answer.contains(q.prompt.toLowerCase());
  }

  @override
  Widget build(BuildContext context) {
    if (_current >= widget.questions.length) {
      final passed = _outcomes.values.where((v) => v).length >= widget.passThreshold;
      return _ResultView(passed: passed);
    }
    final q = widget.questions[_current];
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      appBar: AppBar(
        backgroundColor: MezaColors.surfaceVoid,
        elevation: 0,
        title: Text(
          'recovery',
          style: MezaTypography.titleLarge.copyWith(
            color: MezaColors.inkPrimary,
          ),
        ),
        iconTheme: const IconThemeData(color: MezaColors.inkMuted),
      ),
      body: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            _Progress(
              index: _current,
              total: widget.questions.length,
            ),
            const SizedBox(height: 32),
            Text(
              q.prompt,
              style: MezaTypography.memoryContent(
                size: 24,
                soft: MezaTypography.frauncesSoft,
                color: MezaColors.inkPrimary,
              ),
            ),
            const SizedBox(height: 24),
            if (q.isMultipleChoice)
              ..._buildChoices(q)
            else
              _buildFreeText(),
            const Spacer(),
            Align(
              alignment: Alignment.centerRight,
              child: ElevatedButton(
                onPressed: _canSubmit(q) ? _submit : null,
                style: ElevatedButton.styleFrom(
                  backgroundColor: MezaColors.accentEmerald,
                  foregroundColor: MezaColors.surfaceVoid,
                  disabledBackgroundColor: MezaColors.surfaceOverlay,
                  disabledForegroundColor: MezaColors.inkSubtle,
                  padding:
                      const EdgeInsets.symmetric(horizontal: 24, vertical: 14),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(12),
                  ),
                ),
                child: Text(
                  _current == widget.questions.length - 1 ? 'finish' : 'next',
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  bool _canSubmit(QuizQuestionView q) {
    if (q.isMultipleChoice) return _selectedChoiceIndex != null;
    return _freeText.text.trim().isNotEmpty;
  }

  List<Widget> _buildChoices(QuizQuestionView q) {
    return [
      for (int i = 0; i < q.choices.length; i++)
        Padding(
          padding: const EdgeInsets.only(bottom: 10),
          child: _ChoiceTile(
            text: q.choices[i],
            selected: _selectedChoiceIndex == i,
            onTap: () => setState(() => _selectedChoiceIndex = i),
          ),
        ),
    ];
  }

  Widget _buildFreeText() {
    return TextField(
      controller: _freeText,
      onChanged: (_) => setState(() {}),
      autofocus: true,
      maxLines: 3,
      minLines: 1,
      style: MezaTypography.bodyLarge.copyWith(color: MezaColors.inkPrimary),
      decoration: InputDecoration(
        filled: true,
        fillColor: MezaColors.surfaceRaised,
        hintText: 'your answer',
        hintStyle: MezaTypography.bodyLarge.copyWith(
          color: MezaColors.inkSubtle,
        ),
        border: OutlineInputBorder(
          borderSide: BorderSide.none,
          borderRadius: BorderRadius.circular(12),
        ),
        contentPadding: const EdgeInsets.all(16),
      ),
    );
  }
}

class _ChoiceTile extends StatelessWidget {
  const _ChoiceTile({
    required this.text,
    required this.selected,
    required this.onTap,
  });

  final String text;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final bg = selected ? MezaColors.accentEmerald.withValues(alpha: 0.18) : MezaColors.surfaceRaised;
    final border = selected ? MezaColors.accentEmerald : Colors.transparent;
    return Material(
      color: bg,
      borderRadius: BorderRadius.circular(12),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.all(16),
          decoration: BoxDecoration(
            border: Border.all(color: border, width: 1.5),
            borderRadius: BorderRadius.circular(12),
          ),
          child: Row(
            children: [
              Container(
                width: 18,
                height: 18,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  border: Border.all(
                    color: selected
                        ? MezaColors.accentEmerald
                        : MezaColors.inkMuted,
                    width: 2,
                  ),
                  color: selected
                      ? MezaColors.accentEmerald
                      : Colors.transparent,
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Text(
                  text,
                  style: MezaTypography.bodyLarge.copyWith(
                    color: MezaColors.inkPrimary,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _Progress extends StatelessWidget {
  const _Progress({required this.index, required this.total});

  final int index;
  final int total;

  @override
  Widget build(BuildContext context) {
    final pct = total == 0 ? 0.0 : (index / total);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        // No "question 3 of 7" metric — just a warm bar.
        Container(
          height: 4,
          decoration: BoxDecoration(
            color: MezaColors.surfaceRaised,
            borderRadius: BorderRadius.circular(2),
          ),
          child: FractionallySizedBox(
            alignment: Alignment.centerLeft,
            widthFactor: pct,
            child: Container(
              decoration: BoxDecoration(
                color: MezaColors.accentEmber,
                borderRadius: BorderRadius.circular(2),
              ),
            ),
          ),
        ),
      ],
    );
  }
}

class _ResultView extends StatelessWidget {
  const _ResultView({required this.passed});

  final bool passed;

  @override
  Widget build(BuildContext context) {
    final text = passed
        ? "welcome back.\ni've got everything."
        : "i don't think that was you.\nwe'll pause here and you can come back when you're ready.";
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      body: Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Text(
            text,
            textAlign: TextAlign.center,
            style: MezaTypography.memoryContent(
              size: 26,
              soft: MezaTypography.frauncesVerySoft,
              color: MezaColors.inkPrimary,
            ),
          ),
        ),
      ),
    );
  }
}
