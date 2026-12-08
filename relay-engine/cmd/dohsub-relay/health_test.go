package main

import (
 "fmt"
 "io"
 "net"
 "os"
 "syscall"
 "testing"
)

func TestFirstReadError(t *testing.T){
 for err,want:=range map[error]string{io.EOF:"eof",io.ErrUnexpectedEOF:"unexpected_eof",syscall.ECONNRESET:"connection_reset",net.ErrClosed:"closed",os.ErrDeadlineExceeded:"timeout"}{
  if got:=firstReadError(fmt.Errorf("read: %w",err));got!=want{t.Errorf("firstReadError(%v) = %s, want %s",err,got,want)}
 }
}
