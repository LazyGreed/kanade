#!/bin/sh
# kanade-sdk v1 widget
completed=3
goal=5
kanade_widget practice 60 'Piano practice' "$completed of $goal pieces" "$((100 * completed / goal))"
