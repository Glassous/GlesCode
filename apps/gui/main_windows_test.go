package main

import "testing"

func TestWindowTitle(t *testing.T) {
	cases := []struct {
		in   string
		want string
	}{
		{"", "GlesCode"},
		{`C:\Users\dev\demo`, "demo — GlesCode"},
		{`C:\`, `C:\ — GlesCode`},
		{`D:\`, `D:\ — GlesCode`},
	}
	for _, tc := range cases {
		if got := windowTitle(tc.in); got != tc.want {
			t.Errorf("windowTitle(%q) = %q, want %q", tc.in, got, tc.want)
		}
	}
}
